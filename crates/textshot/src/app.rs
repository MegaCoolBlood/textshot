//! Application core: the hidden main window, tray icon, global hotkeys and their actions.

use crate::gfx::{graphics_loss, Frame, Gfx};
use crate::image::Image;
use crate::overlay;
use crate::paths::AppPaths;
use crate::win::tray::{self, MenuItem, WM_TRAY};
use crate::win::util::{hiword, loword, pcwstr, wide};
use crate::win::{autostart, capture, clipboard, shell, wic};
use anyhow::{anyhow, bail, Context, Result};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use textshot_core::config::{Config, GlobalAction};
use textshot_core::geometry::{PointI, RectI};
use textshot_core::hotkey::{Hotkey, Modifiers};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT,
    WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, SetProcessWorkingSetSize,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, GetMessageW,
    LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
    SetForegroundWindow, TranslateMessage, CW_USEDEFAULT, IDC_ARROW, MSG, WM_APP, WM_COMMAND,
    WM_DESTROY, WM_DESTROYCLIPBOARD, WM_HOTKEY, WM_LBUTTONUP, WM_RBUTTONUP, WM_RENDERALLFORMATS,
    WM_RENDERFORMAT, WM_TIMER, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};

mod ocr_options;
mod options;
mod outputs;
mod update;

const CLASS_NAME: PCWSTR = w!("TextShot.MainWindow");

/// Delivers the result of background work (`outputs::JobResult` behind `lParam`).
const WM_JOB_DONE: u32 = WM_APP + 2;

const ID_CAPTURE: usize = 1001;
const ID_LAST: usize = 1002;
const ID_OPEN_FOLDER: usize = 1003;
const ID_SAVE_CLIPBOARD: usize = 1004;
const ID_OPTIONS: usize = 1006;
const ID_UPDATE: usize = 1007;
const ID_EXIT: usize = 1099;

/// Window messages registered with the system.
struct Messages {
    taskbar_created: u32,
    capture: u32,
    quit: u32,
}

fn messages() -> &'static Messages {
    static M: OnceLock<Messages> = OnceLock::new();
    // SAFETY: registering window messages has no preconditions.
    M.get_or_init(|| unsafe {
        Messages {
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            capture: RegisterWindowMessageW(w!("TextShot.Capture")),
            quit: RegisterWindowMessageW(w!("TextShot.Quit")),
        }
    })
}

/// The frozen screen of the latest capture, shown again by "last screenshot".
#[derive(Clone)]
enum LastShot {
    /// On the GPU, together with the devices that own it.
    Gpu(Rc<Gfx>, Frame),
    /// In system memory, while the graphics devices are not kept (`prewarm` is off).
    Cpu(Arc<Image>, PointI),
}

/// Background work (text recognition, the Lens helper) that an update restart must not cut off.
#[derive(Clone, Default)]
struct Jobs(Arc<AtomicUsize>);

/// Marks a running job until it is dropped at the end of its thread.
struct JobGuard(Arc<AtomicUsize>);

impl Jobs {
    fn start(&self) -> JobGuard {
        self.0.fetch_add(1, Ordering::SeqCst);
        JobGuard(self.0.clone())
    }

    fn active(&self) -> bool {
        self.0.load(Ordering::SeqCst) > 0
    }
}

impl Drop for JobGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct App {
    hwnd: Cell<HWND>,
    cfg: RefCell<Config>,
    paths: AppPaths,
    gfx: RefCell<Option<Rc<Gfx>>>,
    last: RefCell<Option<LastShot>>,
    /// An options dialog is open; hotkeys and menu commands are ignored meanwhile.
    dialog_open: Cell<bool>,
    /// Nested modal loops (tray menu, file dialog) that are running.
    modal: Cell<u32>,
    jobs: Jobs,
    update: RefCell<update::UpdateState>,
}

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

/// Runs `f` with the application object. The thread-local borrow is released first so that
/// handlers may start nested message loops.
fn with_app<R>(f: impl FnOnce(&Rc<App>) -> R) -> Option<R> {
    let app = APP.with(|a| a.borrow().clone())?;
    Some(f(&app))
}

fn hotkey_label(hk: Hotkey) -> String {
    format!("\t{hk}")
}

fn modifiers(m: Modifiers) -> HOT_KEY_MODIFIERS {
    let mut out = MOD_NOREPEAT;
    for (flag, win) in [
        (Modifiers::CTRL, MOD_CONTROL),
        (Modifiers::ALT, MOD_ALT),
        (Modifiers::SHIFT, MOD_SHIFT),
        (Modifiers::WIN, MOD_WIN),
    ] {
        if m.contains(flag) {
            out |= win;
        }
    }
    out
}

impl App {
    fn new(paths: AppPaths, cfg: Config) -> Self {
        Self {
            hwnd: Cell::new(HWND::default()),
            cfg: RefCell::new(cfg),
            paths,
            gfx: RefCell::new(None),
            last: RefCell::new(None),
            dialog_open: Cell::new(false),
            modal: Cell::new(0),
            jobs: Jobs::default(),
            update: RefCell::new(update::UpdateState::default()),
        }
    }

    fn hotkey_id(action: GlobalAction) -> i32 {
        GlobalAction::ALL
            .iter()
            .position(|a| *a == action)
            .map_or(0, |i| i as i32 + 1)
    }

    fn register_hotkeys(&self) {
        let cfg = self.cfg.borrow();
        let mut failed = Vec::new();
        for action in GlobalAction::ALL {
            let hk = cfg.hotkeys.global.get(action);
            // SAFETY: the window belongs to this thread.
            let r = unsafe {
                RegisterHotKey(
                    Some(self.hwnd.get()),
                    Self::hotkey_id(action),
                    modifiers(hk.mods),
                    u32::from(hk.vk),
                )
            };
            if let Err(e) = r {
                log::warn!("cannot register {} for {action:?}: {e}", hk);
                failed.push(format!("{} ({})", hk, action.label()));
            }
        }
        if !failed.is_empty() {
            tray::balloon(
                self.hwnd.get(),
                "TextShot",
                &format!(
                    "These hotkeys are used by another program:\n{}",
                    failed.join("\n")
                ),
                true,
            );
        }
    }

    fn unregister_hotkeys(&self) {
        for action in GlobalAction::ALL {
            // SAFETY: unregistering an id that was never registered just fails.
            unsafe {
                let _ = UnregisterHotKey(Some(self.hwnd.get()), Self::hotkey_id(action));
            }
        }
    }

    fn on_hotkey(&self, id: i32) {
        if let Some(action) = GlobalAction::ALL
            .into_iter()
            .find(|a| Self::hotkey_id(*a) == id)
        {
            self.run_action(action);
        }
    }

    fn run_action(&self, action: GlobalAction) {
        if self.dialog_open.get() {
            return;
        }
        let result = match action {
            GlobalAction::MakeScreenshot => self.open_with_retry(Self::start_capture),
            GlobalAction::FullScreenshot => self.copy_full_screenshot(),
            GlobalAction::WindowScreenshot => self.copy_window_screenshot(),
            GlobalAction::LastScreenshot => self.open_with_retry(Self::show_last),
            GlobalAction::OpenFolder => self.open_folder(),
        };
        if let Err(e) = result {
            log::error!("{action:?} failed: {e:#}");
            tray::balloon(self.hwnd.get(), "TextShot", &format!("{e:#}"), true);
        }
    }

    fn open_with_retry(&self, mut open: impl FnMut(&Self) -> Result<()>) -> Result<()> {
        let mut retried = false;
        loop {
            match open(self) {
                Err(e) if graphics_loss(&e).is_some() => {
                    self.discard_graphics();
                    if retried {
                        return Err(e);
                    }
                    log::warn!("graphics lost, retrying with new devices: {e:#}");
                    retried = true;
                }
                result => return result,
            }
        }
    }

    fn gfx(&self) -> Result<Rc<Gfx>> {
        if let Some(g) = self.gfx.borrow().as_ref() {
            return Ok(g.clone());
        }
        let t = Instant::now();
        let g = Rc::new(Gfx::new()?);
        log::info!("graphics devices created in {:?}", t.elapsed());
        *self.gfx.borrow_mut() = Some(g.clone());
        Ok(g)
    }

    /// Freezes the screen and shows the selection overlay.
    fn start_capture(&self) -> Result<()> {
        let t = Instant::now();
        let gfx = self.gfx()?;
        let frame = capture::freeze(&gfx)?;
        let (width, height) = frame.size();
        log::info!("captured {width}x{height} in {:?}", t.elapsed());
        *self.last.borrow_mut() = Some(LastShot::Gpu(gfx.clone(), frame.clone()));
        self.show_overlay(gfx, &frame)
    }

    fn show_last(&self) -> Result<()> {
        let last = self
            .last
            .borrow()
            .clone()
            .ok_or_else(|| anyhow!("There is no screenshot yet"))?;
        let (gfx, frame) = match last {
            LastShot::Gpu(gfx, frame) => (gfx, frame),
            LastShot::Cpu(image, origin) => {
                let gfx = self.gfx()?;
                let bitmap = gfx.bitmap_from_image(&image)?;
                (gfx, Frame { bitmap, origin })
            }
        };
        self.show_overlay(gfx, &frame)
    }

    fn show_overlay(&self, gfx: Rc<Gfx>, frame: &Frame) -> Result<()> {
        let cfg = self.cfg.borrow().clone();
        overlay::open(
            gfx,
            frame,
            &cfg,
            Box::new(|outcome, settings| {
                with_app(|a| {
                    a.remember_tool_settings(settings);
                    match outcome {
                        Ok(outcome) => a.on_overlay_done(outcome),
                        Err(e) => {
                            if graphics_loss(&e).is_some() {
                                a.discard_graphics();
                            }
                            log::error!("overlay failed: {e:#}");
                            tray::balloon(a.hwnd.get(), "TextShot", &format!("{e:#}"), true);
                        }
                    }
                    a.release_graphics();
                });
            }),
        )
    }

    /// Without `prewarm` the graphics devices are not kept between captures: the last
    /// screenshot moves from video to system memory and the devices are released.
    fn release_graphics(&self) {
        if self.cfg.borrow().general.prewarm {
            return;
        }
        self.discard_graphics();
        // This mode prefers a small footprint over latency: hand the pages of the dropped devices
        // back to Windows instead of keeping them in the working set.
        // SAFETY: trimming the working set of the current process has no preconditions.
        unsafe {
            let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        }
    }

    /// Keep the original pixels if still readable, never a frame tied to a discarded device.
    fn discard_graphics(&self) {
        let last = self.last.borrow_mut().take();
        let last = match last {
            Some(LastShot::Gpu(gfx, frame)) => {
                let (width, height) = frame.size();
                let all = RectI::from_size(0, 0, width as i32, height as i32);
                match gfx.read_back(&frame.bitmap, all) {
                    Ok(image) => Some(LastShot::Cpu(Arc::new(image), frame.origin)),
                    Err(e) => {
                        log::warn!("cannot keep the last screenshot: {e:#}");
                        None
                    }
                }
            }
            other => other,
        };
        *self.last.borrow_mut() = last;
        *self.gfx.borrow_mut() = None;
    }

    /// Keeps the pen, font and list state of the last capture for the next one.
    fn remember_tool_settings(&self, settings: overlay::ToolSettings) {
        let mut cfg = self.cfg.borrow_mut();
        if cfg.pen != settings.pen
            || cfg.font != settings.font
            || cfg.general.layers_open != settings.layers_open
        {
            cfg.pen = settings.pen;
            cfg.font = settings.font;
            cfg.general.layers_open = settings.layers_open;
            self.paths.save_config(&cfg);
        }
    }

    fn copy_full_screenshot(&self) -> Result<()> {
        let gfx = self.gfx.borrow().clone();
        let img = capture::grab(gfx.as_deref(), capture::virtual_screen())?;
        clipboard::set_image(self.hwnd.get(), Arc::new(img))
    }

    fn copy_window_screenshot(&self) -> Result<()> {
        let rect = capture::foreground_window_rect()
            .ok_or_else(|| anyhow!("There is no active window"))?;
        let gfx = self.gfx.borrow().clone();
        let img = capture::grab(gfx.as_deref(), rect)?;
        clipboard::set_image(self.hwnd.get(), Arc::new(img))
    }

    fn save_folder(&self) -> std::path::PathBuf {
        let cfg = self.cfg.borrow();
        let configured = std::path::PathBuf::from(&cfg.general.last_save_folder);
        if !cfg.general.last_save_folder.is_empty() && configured.is_dir() {
            configured
        } else {
            shell::pictures_folder().unwrap_or_else(|| self.paths.temp_dir.clone())
        }
    }

    fn open_folder(&self) -> Result<()> {
        shell::open_path(&self.save_folder())
    }

    fn show_menu(&self) {
        let cfg = self.cfg.borrow();
        let g = &cfg.hotkeys.global;
        let (update_label, update_enabled) = self.update_menu_label();
        let items = [
            MenuItem::new(
                ID_CAPTURE,
                format!("Make screenshot{}", hotkey_label(g.make_screenshot)),
            ),
            MenuItem::new(
                ID_LAST,
                format!("Last screenshot{}", hotkey_label(g.last_screenshot)),
            )
            .enabled(self.last.borrow().is_some()),
            MenuItem::new(
                ID_OPEN_FOLDER,
                format!("Open screenshot folder{}", hotkey_label(g.open_folder)),
            ),
            MenuItem::new(ID_SAVE_CLIPBOARD, "Save clipboard image...")
                .enabled(clipboard::has_image()),
            MenuItem::separator(),
            MenuItem::new(ID_OPTIONS, "Options..."),
            MenuItem::new(ID_UPDATE, update_label).enabled(update_enabled),
            MenuItem::new(ID_EXIT, "Exit"),
        ];
        drop(cfg);
        self.modal(|| tray::show_menu(self.hwnd.get(), &items));
    }

    /// Runs a nested modal loop (menu, file dialog) during which no update restart happens.
    fn modal<R>(&self, f: impl FnOnce() -> R) -> R {
        self.modal.set(self.modal.get() + 1);
        let result = f();
        self.modal.set(self.modal.get() - 1);
        result
    }

    /// Shows the options dialog and applies the result.
    fn open_options(&self) {
        if self.dialog_open.replace(true) {
            return;
        }
        let hwnd = self.hwnd.get();
        // SAFETY: bringing our own hidden window to the front so the dialog is not buried.
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
        // Registered hotkeys would swallow the keys the hotkey boxes are meant to record.
        self.unregister_hotkeys();
        let current = self.cfg.borrow().clone();
        if let Some(edited) = options::show(hwnd, &self.paths.config_dir, current) {
            self.apply_config(edited);
        }
        self.register_hotkeys();
        self.dialog_open.set(false);
    }

    /// Makes `new` the active configuration and stores it.
    fn apply_config(&self, mut new: Config) {
        new.sanitize();
        let before = self.cfg.borrow().general.autostart;
        if new.general.autostart != before {
            if let Err(e) = self.set_autostart(new.general.autostart) {
                log::warn!("autostart: {e:#}");
                tray::balloon(
                    self.hwnd.get(),
                    "TextShot",
                    &format!("Cannot change the start with Windows setting: {e:#}"),
                    true,
                );
                new.general.autostart = before;
            }
        }
        let prewarm = new.general.prewarm;
        let mode_changed = new.update.mode != self.cfg.borrow().update.mode;
        self.paths.save_config(&new);
        *self.cfg.borrow_mut() = new;
        if mode_changed {
            self.update_mode_changed();
        }
        if prewarm {
            if let Err(e) = self.gfx() {
                log::warn!("cannot prepare the graphics devices: {e:#}");
            }
        } else {
            self.release_graphics();
        }
    }

    fn set_autostart(&self, enabled: bool) -> Result<()> {
        let exe = std::env::current_exe().context("cannot find the program file")?;
        autostart::set(enabled, &exe)
    }

    /// Points the autostart entry at this program file if the user enabled it, e.g. after the
    /// program was moved.
    fn sync_autostart(&self) {
        if !self.cfg.borrow().general.autostart {
            return;
        }
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        if !autostart::is_enabled_for(&exe) {
            if let Err(e) = autostart::set(true, &exe) {
                log::warn!("cannot refresh the autostart entry: {e:#}");
            }
        }
    }

    fn on_command(&self, id: usize) {
        if self.dialog_open.get() {
            return;
        }
        match id {
            ID_CAPTURE => self.run_action(GlobalAction::MakeScreenshot),
            ID_LAST => self.run_action(GlobalAction::LastScreenshot),
            ID_OPEN_FOLDER => self.run_action(GlobalAction::OpenFolder),
            ID_OPTIONS => self.open_options(),
            ID_UPDATE => self.on_update_menu(),
            ID_SAVE_CLIPBOARD => {
                if let Err(e) = self.save_clipboard() {
                    log::error!("saving the clipboard image failed: {e:#}");
                    tray::balloon(self.hwnd.get(), "TextShot", &format!("{e:#}"), true);
                }
            }
            // SAFETY: closing our own window from its message handler.
            ID_EXIT => unsafe {
                let _ = DestroyWindow(self.hwnd.get());
            },
            _ => {}
        }
    }

    fn on_tray(&self, mouse_message: u32) {
        match mouse_message {
            WM_LBUTTONUP => self.run_action(GlobalAction::MakeScreenshot),
            WM_RBUTTONUP => self.show_menu(),
            _ => {}
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let m = messages();
    if msg == m.taskbar_created {
        if let Err(e) = tray::add(hwnd) {
            log::warn!("cannot re-add the tray icon: {e:#}");
        }
        return LRESULT(0);
    }
    if msg == m.capture {
        with_app(|a| a.run_action(GlobalAction::MakeScreenshot));
        return LRESULT(0);
    }
    if msg == m.quit {
        // SAFETY: closing our own window.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return LRESULT(0);
    }
    match msg {
        WM_HOTKEY => {
            with_app(|a| a.on_hotkey(wparam.0 as i32));
            LRESULT(0)
        }
        WM_TRAY => {
            with_app(|a| a.on_tray(loword(lparam.0 as usize).into()));
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == update::ID_UPDATE_TIMER => {
            with_app(|a| a.on_update_timer());
            LRESULT(0)
        }
        WM_COMMAND => {
            if hiword(wparam.0) == 0 {
                with_app(|a| a.on_command(usize::from(loword(wparam.0))));
            }
            LRESULT(0)
        }
        WM_JOB_DONE => {
            // SAFETY: the pointer was produced by `Box::into_raw` in `outputs::post` and is
            // delivered exactly once.
            let job = unsafe { Box::from_raw(lparam.0 as *mut outputs::JobResult) };
            with_app(|a| a.on_job_done(*job));
            LRESULT(0)
        }
        WM_RENDERFORMAT => {
            clipboard::on_render_format(wparam.0 as u32);
            LRESULT(0)
        }
        WM_RENDERALLFORMATS => {
            clipboard::on_render_all_formats(hwnd);
            LRESULT(0)
        }
        WM_DESTROYCLIPBOARD => {
            clipboard::on_destroy_clipboard();
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: ends the message loop of this thread.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: default processing for everything else.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Holds the named mutex that marks the running instance.
struct InstanceGuard(HANDLE);

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateMutexW.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Names that tell instances apart: the mutex of the single-instance check and the title of
/// the main window that a second launch looks for.
struct InstanceNames {
    mutex: Vec<u16>,
    title: Vec<u16>,
}

impl InstanceNames {
    fn of(paths: &AppPaths) -> InstanceNames {
        match &paths.instance {
            Some(id) => InstanceNames {
                mutex: wide(&format!("Local\\TextShot.SingleInstance.{id}")),
                title: wide(&format!("TextShot {id}")),
            },
            None => InstanceNames {
                mutex: wide("Local\\TextShot.SingleInstance"),
                title: wide("TextShot"),
            },
        }
    }
}

/// `Some` if this is the first instance.
fn acquire_instance(names: &InstanceNames) -> Result<Option<InstanceGuard>> {
    // SAFETY: the name is a valid NUL-terminated string.
    unsafe {
        let h = CreateMutexW(None, false, pcwstr(&names.mutex))
            .context("cannot create the instance mutex")?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(h);
            return Ok(None);
        }
        Ok(Some(InstanceGuard(h)))
    }
}

/// Finds the main window of the running instance, waiting briefly while it starts up.
fn find_running_window(names: &InstanceNames) -> Option<HWND> {
    for _ in 0..40 {
        // SAFETY: plain lookup by class name and title.
        if let Ok(h) = unsafe { FindWindowW(CLASS_NAME, pcwstr(&names.title)) } {
            return Some(h);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

fn create_main_window(app_ptr: *const App, names: &InstanceNames) -> Result<HWND> {
    // SAFETY: standard window class registration and creation; `app_ptr` outlives the window.
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        if RegisterClassExW(&class) == 0 {
            bail!("cannot register the main window class");
        }
        Ok(CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CLASS_NAME,
            pcwstr(&names.title),
            WS_POPUP,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            0,
            0,
            None,
            None,
            Some(hinst),
            Some(app_ptr.cast()),
        )?)
    }
}

/// What the process should do after parsing the command line.
pub struct Launch {
    pub capture: bool,
    pub quit: bool,
    /// Started by an update: the process id of the instance that installed it.
    pub after_update: Option<u32>,
}

/// Starts the application, or forwards the request to the instance that is already running.
pub fn run(paths: AppPaths, launch: Launch) -> Result<()> {
    wic::init_com();
    if let Some(pid) = launch.after_update {
        update::wait_for_previous(pid);
    }
    let names = InstanceNames::of(&paths);
    let Some(_instance) = acquire_instance(&names)? else {
        let hwnd = find_running_window(&names)
            .ok_or_else(|| anyhow!("another instance is starting but did not appear"))?;
        let m = messages();
        let msg = if launch.quit {
            m.quit
        } else if launch.capture {
            m.capture
        } else {
            log::info!("TextShot is already running");
            return Ok(());
        };
        // SAFETY: posting a registered message to a foreign window is always allowed.
        unsafe { PostMessageW(Some(hwnd), msg, WPARAM(0), LPARAM(0)) }
            .context("cannot reach the running instance")?;
        return Ok(());
    };
    if launch.quit {
        log::info!("no running instance to quit");
        return Ok(());
    }

    let cfg = paths.load_config();
    let app = Rc::new(App::new(paths, cfg));
    APP.with(|a| *a.borrow_mut() = Some(app.clone()));
    let hwnd = create_main_window(Rc::as_ptr(&app), &names)?;
    app.hwnd.set(hwnd);

    tray::add(hwnd)?;
    outputs::purge_temp_files(&app.paths.temp_dir);
    app.sync_autostart();
    app.register_hotkeys();
    if app.cfg.borrow().general.prewarm {
        if let Err(e) = app.gfx() {
            log::warn!("cannot prepare the graphics devices: {e:#}");
        }
    }
    app.start_updates(launch.after_update.is_some());
    if launch.capture {
        app.run_action(GlobalAction::MakeScreenshot);
    }
    log::info!(
        "TextShot {} is running (pid {})",
        env!("CARGO_PKG_VERSION"),
        std::process::id()
    );

    // SAFETY: the standard message loop; `msg` is only used by this thread.
    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    app.unregister_hotkeys();
    tray::remove(hwnd);
    APP.with(|a| *a.borrow_mut() = None);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, E_ACCESSDENIED};
    use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED;

    #[test]
    fn lost_target_reopens_the_frozen_image_on_a_new_device() -> Result<()> {
        let app = App::new(AppPaths::resolve(None), Config::default());
        let old = app.gfx()?;
        let image = Image::new(1, 1, vec![10, 20, 30, 255]);
        let origin = PointI::new(-500, 25);
        let frame = Frame {
            bitmap: old.bitmap_from_image(&image)?,
            origin,
        };
        *app.last.borrow_mut() = Some(LastShot::Gpu(old.clone(), frame));
        let mut attempts = 0;
        app.open_with_retry(|app| {
            attempts += 1;
            if attempts == 1 {
                return Err(windows::core::Error::from_hresult(D2DERR_RECREATE_TARGET))
                    .context("cannot draw the overlay");
            }
            assert!(!Rc::ptr_eq(&old, &app.gfx()?));
            let last = app.last.borrow();
            let Some(LastShot::Cpu(saved, at)) = last.as_ref() else {
                bail!("lost the frozen image");
            };
            assert_eq!(*at, origin);
            assert_eq!(saved.bgra[..3], image.bgra[..3]);
            Ok(())
        })?;
        assert_eq!(attempts, 2);
        Ok(())
    }

    #[test]
    fn persistent_device_loss_is_bounded_and_other_errors_are_not_retried() {
        for (code, expected) in [(DXGI_ERROR_DEVICE_REMOVED, 2), (E_ACCESSDENIED, 1)] {
            let app = App::new(AppPaths::resolve(None), Config::default());
            let mut attempts = 0;
            let err = app
                .open_with_retry(|app| {
                    attempts += 1;
                    app.gfx()?;
                    Err(windows::core::Error::from_hresult(code).into())
                })
                .unwrap_err();
            assert_eq!(
                err.downcast_ref::<windows::core::Error>().unwrap().code(),
                code
            );
            assert_eq!(attempts, expected);
            assert_eq!(
                app.gfx.borrow().is_none(),
                code == DXGI_ERROR_DEVICE_REMOVED
            );
        }
    }
}
