//! Helpers for the end-to-end tests: start the real `textshot.exe` with its own configuration
//! directory and drive it with window messages.
//!
//! Nothing here sends keystrokes or mouse input to other programs; messages only go to windows
//! of the process that was started. Because of `--config-dir` such an instance is separate from
//! a TextShot the user is running.

#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use textshot_core::config::{Config, UpdateMode};
use textshot_core::geometry::{PointI, RectI};
use textshot_core::layers::{LayerButton, PanelLayout};
use windows::core::{w, BOOL, HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, COLORREF, HWND, LPARAM, LRESULT, RECT, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, UpdateWindow};
use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::CF_DIB;
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, OpenInputDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_SWITCHDESKTOP,
};
use windows::Win32::System::Threading::{
    OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, EnumWindows, GetClassNameW, GetMessageW,
    GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible,
    PostMessageW, PostQuitMessage, RegisterClassExW, ShowWindow, TranslateMessage, GWL_EXSTYLE,
    MSG, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOWNA,
    WM_APP, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP,
    WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

/// Message ids of the application (mirrors `app.rs` and `win/tray.rs`).
pub const ID_CAPTURE: usize = 1001;
pub const ID_LAST: usize = 1002;
pub const WM_TRAY: u32 = WM_APP + 1;
/// `WM_TIMER` of the main window with this id checks for updates right away
/// (`app/update.rs`).
pub const ID_UPDATE_TIMER: usize = 1;
/// `WM_HOTKEY` ids are the 1-based position in `GlobalAction::ALL`.
pub const HOTKEY_MAKE_SCREENSHOT: usize = 1;
pub const HOTKEY_FULL_SCREENSHOT: usize = 2;
pub const HOTKEY_LAST_SCREENSHOT: usize = 4;

pub const VK_ESCAPE: usize = 0x1B;
pub const VK_TAB: usize = 0x09;
pub const VK_RIGHT: usize = 0x27;
pub const VK_BACK: usize = 0x08;
pub const VK_RETURN: usize = 0x0D;
pub const VK_DELETE: usize = 0x2E;
pub const VK_F2: usize = 0x71;
pub const VK_F3: usize = 0x72;
pub const VK_L: usize = 0x4C;
pub const VK_PRIOR: usize = 0x21;
pub const VK_NEXT: usize = 0x22;
pub const VK_END: usize = 0x23;
pub const VK_HOME: usize = 0x24;
/// Number of tools Tab cycles through (`Tool::ALL`).
pub const TOOL_COUNT: usize = 9;
/// Presses of Tab from the Select tool to the Block tool.
pub const TABS_TO_BLOCK: usize = 2;
/// Presses of Tab from the Select tool to the Pixelate tool.
pub const TABS_TO_PIXELATE: usize = 4;
/// Presses of Tab from the Select tool to the Text tool.
pub const TABS_TO_TEXT: usize = 8;

/// Generous on purpose: the tests run on machines without a GPU and with debug builds. The real
/// budgets are measured in `docs/performance.md`.
pub const OVERLAY_BUDGET: Duration = Duration::from_millis(2000);

/// Proof that this test owns the desktop: tests that show windows run one after another.
pub struct Desktop(MutexGuard<'static, ()>);

/// `Some` when the machine has an interactive desktop to show windows on; the tests skip
/// themselves (with a message) otherwise, for example in a service session.
pub fn desktop() -> Option<Desktop> {
    static LOCK: Mutex<()> = Mutex::new(());
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    let available = *AVAILABLE.get_or_init(|| {
        // Physical pixels everywhere, as in the application.
        // SAFETY: plain process setting, done before any window of this process exists.
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        // SAFETY: the handle is closed again right away.
        unsafe {
            match OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_SWITCHDESKTOP) {
                Ok(desktop) => {
                    let _ = CloseDesktop(desktop);
                    true
                }
                Err(_) => false,
            }
        }
    });
    if !available {
        eprintln!("skipped: there is no interactive desktop");
        return None;
    }
    Some(Desktop(LOCK.lock().unwrap_or_else(|e| e.into_inner())))
}

/// Settings for a test instance: hotkeys that no regular instance uses, nothing that touches
/// the registry or the network.
pub fn test_config() -> Config {
    test_config_with_keys(8)
}

/// Like [`test_config`], but the five global hotkeys are Ctrl+Alt+Shift+F`first` and the four
/// following function keys, so two test instances can run at the same time.
pub fn test_config_with_keys(first: u8) -> Config {
    let mut cfg = Config::default();
    let key = |offset: u8| {
        format!("Ctrl+Alt+Shift+F{}", first + offset)
            .parse()
            .unwrap()
    };
    let hotkeys = &mut cfg.hotkeys.global;
    hotkeys.make_screenshot = key(0);
    hotkeys.full_screenshot = key(1);
    hotkeys.window_screenshot = key(2);
    hotkeys.last_screenshot = key(3);
    hotkeys.open_folder = key(4);
    cfg.general.autostart = false;
    cfg.update.mode = UpdateMode::Off;
    cfg
}

fn unique_dir() -> PathBuf {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    std::env::temp_dir().join(format!(
        "textshot-e2e-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// The top-level windows of process `pid` with the given window class.
fn windows_of(pid: u32, class: &str) -> Vec<HWND> {
    struct Search {
        pid: u32,
        class: Vec<u16>,
        found: Vec<HWND>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the `Search` passed to EnumWindows below, alive during the call.
        let search = unsafe { &mut *(data.0 as *mut Search) };
        let mut owner = 0u32;
        let mut name = [0u16; 128];
        // SAFETY: plain queries on a window handle handed out by EnumWindows.
        let len = unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut owner));
            GetClassNameW(hwnd, &mut name)
        };
        if owner == search.pid && name[..len.max(0) as usize] == search.class[..] {
            search.found.push(hwnd);
        }
        BOOL(1)
    }
    let mut search = Search {
        pid,
        class: class.encode_utf16().collect(),
        found: Vec::new(),
    };
    // SAFETY: the callback only runs during this call and `search` outlives it.
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&raw mut search as isize));
    }
    search.found
}

pub fn post(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) {
    // SAFETY: posting a message to a window of the started instance.
    unsafe {
        let _ = PostMessageW(Some(hwnd), msg, WPARAM(wparam), LPARAM(lparam));
    }
}

/// Polls `check` until it returns `Some` or `timeout` passes.
pub fn wait_for<T>(timeout: Duration, mut check: impl FnMut() -> Option<T>) -> Option<T> {
    let until = Instant::now() + timeout;
    loop {
        if let Some(value) = check() {
            return Some(value);
        }
        if Instant::now() >= until {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The union of all monitors in screen coordinates: `(left, top, width, height)`.
pub fn virtual_screen() -> (i32, i32, i32, i32) {
    // SAFETY: GetSystemMetrics has no preconditions.
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

/// The `lparam` of a mouse message for a point in screen coordinates: overlay client
/// coordinates, which start at the top left of the virtual screen.
fn client_point(p: (i32, i32)) -> isize {
    let (left, top, _, _) = virtual_screen();
    ((p.1 - top) << 16 | ((p.0 - left) & 0xFFFF)) as isize
}

/// A point in overlay coordinates (the top left of the virtual screen is 0, 0) as screen
/// coordinates.
pub fn on_screen(p: PointI) -> (i32, i32) {
    let (left, top, _, _) = virtual_screen();
    (p.x + left, p.y + top)
}

/// The center of a button of the list of drawings, in screen coordinates.
pub fn button_center(panel: &PanelLayout, button: LayerButton) -> (i32, i32) {
    let (_, rect) = panel
        .buttons
        .iter()
        .find(|(b, _)| *b == button)
        .expect("every button has a place");
    on_screen(rect.center())
}

/// The center of a row of the list of drawings, in screen coordinates.
pub fn row_center(panel: &PanelLayout, row: usize) -> (i32, i32) {
    on_screen(panel.row_rect(row).expect("the row is visible").center())
}

/// Reads the list of drawings from a line of the log: its rectangle in overlay coordinates, the
/// UI scale, the number of drawings and the first visible row.
fn parse_panel(line: &str) -> Option<(PanelLayout, usize, usize)> {
    let rest = line.split("list of drawings at ").nth(1)?;
    let mut words = rest.split_whitespace();
    let mut edges = words.next()?.split(',').map(|v| v.parse::<i32>().ok());
    let (left, top) = (edges.next()??, edges.next()??);
    let (right, bottom) = (edges.next()??, edges.next()??);
    let scale: f32 = words.nth(1)?.parse().ok()?;
    let total: usize = words.nth(1)?.parse().ok()?;
    let first: usize = words.nth(3)?.parse().ok()?;
    let rect = RectI::new(left, top, right, bottom);
    Some((PanelLayout::at(rect, scale, total, first), total, first))
}

/// A running `textshot.exe` that is closed (and its files removed) when dropped.
pub struct Instance {
    pub dir: PathBuf,
    /// The program file the instance runs.
    pub exe: PathBuf,
    child: Child,
}

impl Instance {
    /// Starts an instance with `cfg` and waits until its main window exists.
    pub fn start(desktop: &Desktop, cfg: &Config) -> Instance {
        Self::launch(desktop, cfg, false)
    }

    /// Like [`Instance::start`], but runs a copy of `textshot.exe` in the configuration
    /// directory, so an update may replace the program file.
    pub fn start_copy(desktop: &Desktop, cfg: &Config) -> Instance {
        Self::launch(desktop, cfg, true)
    }

    fn launch(_desktop: &Desktop, cfg: &Config, copy: bool) -> Instance {
        let dir = unique_dir();
        std::fs::create_dir_all(&dir).expect("cannot create the config directory");
        std::fs::write(
            dir.join("config.toml"),
            cfg.to_toml().expect("config as TOML"),
        )
        .expect("cannot write config.toml");
        let exe = if copy {
            let program = dir.join("program");
            std::fs::create_dir_all(&program).expect("cannot create the program directory");
            let exe = program.join("textshot.exe");
            std::fs::copy(env!("CARGO_BIN_EXE_textshot"), &exe).expect("cannot copy textshot.exe");
            exe
        } else {
            PathBuf::from(env!("CARGO_BIN_EXE_textshot"))
        };
        let child = Command::new(&exe)
            .arg("--config-dir")
            .arg(&dir)
            .arg("--verbose")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("cannot start textshot.exe");
        let mut instance = Instance { dir, exe, child };
        // The window exists before the hotkeys are registered and the devices prepared; the log
        // line comes last.
        let started = wait_for(Duration::from_secs(15), || {
            if let Ok(Some(status)) = instance.child.try_wait() {
                panic!("textshot exited early ({status}):\n{}", instance.log());
            }
            let ready = instance.log().contains("is running");
            instance.main_window().filter(|_| ready)
        });
        assert!(
            started.is_some(),
            "not running after 15 s:\n{}",
            instance.log()
        );
        instance
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Runs the executable with this instance's configuration directory and waits for it.
    pub fn cli(&self, args: &[&str]) -> Output {
        run_cli(Some(&self.dir), args)
    }

    pub fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("textshot.log")).unwrap_or_default()
    }

    pub fn main_window(&self) -> Option<HWND> {
        main_window_of(self.pid())
    }

    /// The overlay window, once it is on screen.
    pub fn overlay(&self) -> Option<HWND> {
        windows_of(self.pid(), "TextShot.Overlay")
            .into_iter()
            // SAFETY: plain query on a window handle.
            .find(|h| unsafe { IsWindowVisible(*h) }.as_bool())
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Waits for the overlay; panics with the log when it does not appear.
    pub fn wait_for_overlay(&self, timeout: Duration) -> HWND {
        wait_for(timeout, || self.overlay()).unwrap_or_else(|| {
            panic!("no overlay within {timeout:?}:\n{}", self.log());
        })
    }

    pub fn overlay_is_gone(&self, timeout: Duration) -> bool {
        wait_for(timeout, || self.overlay().is_none().then_some(())).is_some()
    }

    /// Cancels the capture the way the Esc key does.
    pub fn cancel_overlay(&self, overlay: HWND) {
        post(overlay, WM_KEYDOWN, VK_ESCAPE, 0);
        assert!(
            self.overlay_is_gone(Duration::from_secs(5)),
            "the overlay stays after Esc:\n{}",
            self.log()
        );
    }

    /// Presses a key in the overlay with a posted message (modifiers are those of the real
    /// keyboard, so only plain keys are reliable).
    pub fn press_key(&self, overlay: HWND, vk: usize) {
        post(overlay, WM_KEYDOWN, vk, 0);
    }

    /// Waits until the log contains `text`; panics with the log otherwise.
    pub fn wait_for_log(&self, text: &str) {
        self.wait_for_log_within(text, Duration::from_secs(5));
    }

    pub fn wait_for_log_within(&self, text: &str, timeout: Duration) {
        let found = wait_for(timeout, || self.log().contains(text).then_some(()));
        assert!(
            found.is_some(),
            "no `{text}` in the log after {timeout:?}:\n{}",
            self.log()
        );
    }

    /// Drags a selection with posted mouse messages; the points are in screen coordinates.
    pub fn drag_selection(&self, overlay: HWND, from: (i32, i32), to: (i32, i32)) {
        self.drag(overlay, from, to);
    }

    /// Drags with the left button from `from` to `to` (screen coordinates), using posted mouse
    /// messages: a drawing, a selection or a picked-up annotation, depending on the tool.
    pub fn drag(&self, overlay: HWND, from: (i32, i32), to: (i32, i32)) {
        self.drag_with_flags(overlay, from, to, 0);
    }

    pub fn drag_with_flags(&self, overlay: HWND, from: (i32, i32), to: (i32, i32), flags: usize) {
        let middle = ((from.0 + to.0) / 2, (from.1 + to.1) / 2);
        post(overlay, WM_LBUTTONDOWN, 1 | flags, client_point(from));
        post(overlay, WM_MOUSEMOVE, 1 | flags, client_point(middle));
        post(overlay, WM_MOUSEMOVE, 1 | flags, client_point(to));
        post(overlay, WM_LBUTTONUP, flags, client_point(to));
    }

    /// Presses and releases the left button at `at` (screen coordinates).
    pub fn click(&self, overlay: HWND, at: (i32, i32)) {
        post(overlay, WM_LBUTTONDOWN, 1, client_point(at));
        post(overlay, WM_LBUTTONUP, 0, client_point(at));
    }

    /// Moves the pointer to `at` (screen coordinates) and turns the wheel by `notches`
    /// (positive is away from the user).
    pub fn wheel(&self, overlay: HWND, at: (i32, i32), notches: i32) {
        post(overlay, WM_MOUSEMOVE, 0, client_point(at));
        let delta = (notches * 120) as i16 as u16 as usize;
        post(overlay, WM_MOUSEWHEEL, delta << 16, 0);
    }

    /// Waits until the overlay has logged the list of drawings showing `drawings` drawings from
    /// row `first`, and returns its layout (overlay coordinates). Only the newest line counts, so
    /// the answer is never the state before the last action.
    pub fn panel(&self, drawings: usize, first: usize) -> PanelLayout {
        let state = || {
            let log = self.log();
            let line = log
                .lines()
                .rev()
                .find(|l| l.contains("list of drawings at "))?;
            parse_panel(line).filter(|(_, total, f)| (*total, *f) == (drawings, first))
        };
        match wait_for(Duration::from_secs(5), state) {
            Some((panel, _, _)) => panel,
            None => panic!(
                "no list of {drawings} drawings from row {first} in the log:\n{}",
                self.log()
            ),
        }
    }

    /// Waits for a line of the log with `prefix` followed by `left,top,right,bottom` and returns
    /// that rectangle (overlay coordinates) from the newest such line.
    pub fn wait_for_rect(&self, prefix: &str) -> RectI {
        let find = || {
            let log = self.log();
            let line = log.lines().rev().find(|l| l.contains(prefix))?;
            let rest = line.split(prefix).nth(1)?.split_whitespace().next()?;
            let mut edges = rest.split(',').map(|v| v.parse::<i32>().ok());
            Some(RectI::new(
                edges.next()??,
                edges.next()??,
                edges.next()??,
                edges.next()??,
            ))
        };
        wait_for(Duration::from_secs(5), find)
            .unwrap_or_else(|| panic!("no `{prefix}` in the log:\n{}", self.log()))
    }

    /// A double-click at `at`, as Windows delivers it: down, up, double-click, up.
    pub fn double_click(&self, overlay: HWND, at: (i32, i32)) {
        let lparam = client_point(at);
        post(overlay, WM_LBUTTONDOWN, 1, lparam);
        post(overlay, WM_LBUTTONUP, 0, lparam);
        post(overlay, WM_LBUTTONDBLCLK, 1, lparam);
        post(overlay, WM_LBUTTONUP, 0, lparam);
    }

    /// Types `text` into a text being edited, one `WM_CHAR` per UTF-16 unit.
    pub fn type_text(&self, overlay: HWND, text: &str) {
        for unit in text.encode_utf16() {
            post(overlay, WM_CHAR, usize::from(unit), 0);
        }
    }

    /// Presses and releases the right mouse button (the overlay ignores it).
    pub fn right_click(&self, overlay: HWND) {
        post(overlay, WM_RBUTTONDOWN, 0, 0);
        post(overlay, WM_RBUTTONUP, 0, 0);
    }

    /// The time the application measured from the request to the visible overlay.
    pub fn overlay_ready_time(&self) -> Option<Duration> {
        duration_after(&self.log(), "overlay ready")
    }

    /// The time the application measured for taking the screenshot.
    pub fn capture_time(&self) -> Option<Duration> {
        duration_after(&self.log(), "captured ")
    }

    /// Number of log lines that contain `text`.
    pub fn log_count(&self, text: &str) -> usize {
        self.log().lines().filter(|l| l.contains(text)).count()
    }

    pub fn post_command(&self, id: usize) {
        post(self.main_window().expect("main window"), WM_COMMAND, id, 0);
    }

    pub fn post_hotkey(&self, id: usize) {
        post(self.main_window().expect("main window"), WM_HOTKEY, id, 0);
    }

    /// A mouse message of the tray icon (`WM_LBUTTONUP` is a left click).
    pub fn post_tray(&self, mouse_message: u32) {
        post(
            self.main_window().expect("main window"),
            WM_TRAY,
            0,
            mouse_message as isize,
        );
    }

    /// Asks the instance to close and waits for the process to end.
    pub fn quit(&mut self) -> bool {
        if let Some(main) = self.main_window() {
            post(main, WM_CLOSE, 0, 0);
        }
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if !self.is_running() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        if !self.quit() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        if std::thread::panicking() {
            eprintln!("--- log of the failed instance ---\n{}", self.log());
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Runs `textshot.exe` with `args` (and `--config-dir`, if given) and waits for the result.
pub fn run_cli(config_dir: Option<&Path>, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_textshot"));
    // After the arguments: the `ocr` command must be the first one.
    command.args(args);
    if let Some(dir) = config_dir {
        command.arg("--config-dir").arg(dir);
    }
    command
        .stdin(Stdio::null())
        .output()
        .expect("cannot run textshot.exe")
}

/// The main window of the TextShot process `pid`.
pub fn main_window_of(pid: u32) -> Option<HWND> {
    windows_of(pid, "TextShot.MainWindow").first().copied()
}

/// Waits until process `pid` has exited; `false` if it still runs after `timeout`.
pub fn wait_for_exit(pid: u32, timeout: Duration) -> bool {
    // SAFETY: the handle is only used for waiting and closed right after.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
            return true;
        };
        let ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
        let exited = WaitForSingleObject(process, ms) == WAIT_OBJECT_0;
        let _ = CloseHandle(process);
        exited
    }
}

/// A TextShot process that the test did not start itself (the one an update starts). It is
/// closed when the value is dropped, and killed if it does not close.
pub struct Started(pub u32);

impl Drop for Started {
    fn drop(&mut self) {
        if let Some(main) = main_window_of(self.0) {
            post(main, WM_CLOSE, 0, 0);
        }
        if wait_for_exit(self.0, Duration::from_secs(5)) {
            return;
        }
        // SAFETY: the handle is only used to end the process and closed right after.
        unsafe {
            if let Ok(process) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, self.0)
            {
                let _ = TerminateProcess(process, 1);
                let _ = WaitForSingleObject(process, 5000);
                let _ = CloseHandle(process);
            }
        }
    }
}

/// SHA-256 of `data` as lowercase hex, the form of `update.toml`.
pub fn sha256_hex(data: &[u8]) -> String {
    let mut digest = [0u8; 32];
    // SAFETY: the pseudo-handle needs no setup; both slices are valid for the call.
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut digest) }
        .ok()
        .expect("SHA-256");
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// The versions in the version resource of a program file (what Explorer shows in its properties).
pub struct VersionResource {
    /// The numeric file version, `major.minor.patch.build`.
    pub fixed: String,
    /// The `FileVersion` string.
    pub file: String,
    /// The `ProductVersion` string.
    pub product: String,
}

/// Reads the version resource of `exe`.
pub fn version_resource(exe: &Path) -> VersionResource {
    let path = HSTRING::from(exe);
    // SAFETY: `data` has the size GetFileVersionInfoSizeW asked for; VerQueryValueW returns
    // pointers into `data` with their length, and they are only read while `data` lives.
    unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        assert!(size > 0, "{} has no version resource", exe.display());
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, None, size, data.as_mut_ptr().cast())
            .expect("GetFileVersionInfoW");
        let query = |block: &str| {
            let (mut value, mut len) = (std::ptr::null_mut(), 0u32);
            let found = VerQueryValueW(
                data.as_ptr().cast(),
                &HSTRING::from(block),
                &mut value,
                &mut len,
            );
            assert!(
                found.as_bool() && !value.is_null(),
                "no {block} in the version resource"
            );
            (value, len as usize)
        };
        let text = |name: &str| {
            let (value, len) = query(&format!("\\StringFileInfo\\040904B0\\{name}"));
            let chars = std::slice::from_raw_parts(value.cast::<u16>(), len);
            String::from_utf16_lossy(chars)
                .trim_end_matches('\0')
                .to_string()
        };
        let fixed = &*query("\\").0.cast::<VS_FIXEDFILEINFO>();
        VersionResource {
            fixed: format!(
                "{}.{}.{}.{}",
                fixed.dwFileVersionMS >> 16,
                fixed.dwFileVersionMS & 0xffff,
                fixed.dwFileVersionLS >> 16,
                fixed.dwFileVersionLS & 0xffff
            ),
            file: text("FileVersion"),
            product: text("ProductVersion"),
        }
    }
}

/// A minimal HTTP server on the loopback interface that stands in for the GitHub releases: it
/// serves fixed files, answers 404 for every other path and records the requested paths.
pub struct FileServer {
    port: u16,
    requests: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl FileServer {
    /// Serves `files` as `(path, content)`, e.g. `("/update.toml", ...)`.
    pub fn start(files: Vec<(&str, Vec<u8>)>) -> FileServer {
        let files: Vec<(String, Vec<u8>)> = files
            .into_iter()
            .map(|(path, body)| (path.to_string(), body))
            .collect();
        let listener = TcpListener::bind("127.0.0.1:0").expect("cannot listen on loopback");
        let port = listener.local_addr().expect("local address").port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (requests, stop) = (requests.clone(), stop.clone());
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(mut stream) = stream else { continue };
                    let Some(path) = request_path(&mut stream) else {
                        continue;
                    };
                    let body = files.iter().find(|(p, _)| *p == path).map(|(_, b)| b);
                    requests.lock().unwrap().push(path);
                    let (status, body) = match body {
                        Some(body) => ("200 OK", body.as_slice()),
                        None => ("404 Not Found", &b""[..]),
                    };
                    let head = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: \
                         application/octet-stream\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(body);
                }
            })
        };
        FileServer {
            port,
            requests,
            stop,
            thread: Some(thread),
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// The paths requested so far, in order.
    pub fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for FileServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wakes the blocking accept.
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Reads an HTTP request head and returns its path.
fn request_path(stream: &mut TcpStream) -> Option<String> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut buf).ok()?;
        if n == 0 {
            return None;
        }
        head.extend_from_slice(&buf[..n]);
    }
    let head = String::from_utf8_lossy(&head);
    head.split_whitespace().nth(1).map(str::to_string)
}

/// The duration at the end of the last log line that contains `prefix`, for lines written as
/// `<prefix> ... in <duration>` with the `Debug` format of a `Duration` (`12.5ms`, `800µs`).
fn duration_after(log: &str, prefix: &str) -> Option<Duration> {
    let line = log.lines().rev().find(|l| l.contains(prefix))?;
    let text: String = line
        .rsplit(" in ")
        .next()?
        .chars()
        .take_while(|c| !c.is_whitespace())
        .collect();
    let split = text.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
    let value: f64 = text[..split].parse().ok()?;
    let seconds = match &text[split..] {
        "s" => value,
        "ms" => value / 1e3,
        "µs" => value / 1e6,
        "ns" => value / 1e9,
        _ => return None,
    };
    Some(Duration::from_secs_f64(seconds))
}

/// Whether `hwnd` is a topmost window that covers exactly the virtual screen.
pub fn covers_virtual_screen(hwnd: HWND) -> bool {
    let mut rect = RECT::default();
    // SAFETY: plain queries on a window handle.
    let (ok, ex_style) = unsafe {
        (
            GetWindowRect(hwnd, &mut rect).is_ok(),
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32,
        )
    };
    let (left, top, width, height) = virtual_screen();
    ok && (
        rect.left,
        rect.top,
        rect.right - rect.left,
        rect.bottom - rect.top,
    ) == (left, top, width, height)
        && ex_style & WS_EX_TOPMOST.0 != 0
}

/// A solid-colored, always-on-top window on screen for as long as the value lives. The window
/// runs on its own thread so it keeps painting while the test waits.
pub struct Swatch {
    hwnd: isize,
    thread: Option<std::thread::JoinHandle<()>>,
}

unsafe extern "system" fn swatch_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_DESTROY {
        // SAFETY: ends the message loop of the swatch thread.
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    // SAFETY: default processing for everything else.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

impl Swatch {
    /// Shows the color `(r, g, b)` at `rect = (left, top, width, height)` in screen coordinates.
    pub fn show(rect: (i32, i32, i32, i32), color: (u8, u8, u8)) -> Swatch {
        let (sender, receiver) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            static CLASS: Once = Once::new();
            // SAFETY: standard class registration, window creation and message loop on a thread
            // that owns the window.
            unsafe {
                let hinst = GetModuleHandleW(None).expect("module handle").into();
                let brush = CreateSolidBrush(COLORREF(
                    u32::from(color.0) | u32::from(color.1) << 8 | u32::from(color.2) << 16,
                ));
                CLASS.call_once(|| {
                    let _ = RegisterClassExW(&WNDCLASSEXW {
                        cbSize: size_of::<WNDCLASSEXW>() as u32,
                        lpfnWndProc: Some(swatch_proc),
                        hInstance: hinst,
                        lpszClassName: w!("TextShot.E2eSwatch"),
                        ..Default::default()
                    });
                });
                let hwnd = CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    w!("TextShot.E2eSwatch"),
                    PCWSTR::null(),
                    WS_POPUP,
                    rect.0,
                    rect.1,
                    rect.2,
                    rect.3,
                    None,
                    None,
                    Some(hinst),
                    None,
                )
                .expect("cannot create the swatch window");
                // The brush is per window; the class has none, so paint it through the
                // window class of this one window.
                windows::Win32::UI::WindowsAndMessaging::SetClassLongPtrW(
                    hwnd,
                    windows::Win32::UI::WindowsAndMessaging::GCLP_HBRBACKGROUND,
                    brush.0 as isize,
                );
                let _ = ShowWindow(hwnd, SW_SHOWNA);
                let _ = UpdateWindow(hwnd);
                sender.send(hwnd.0 as isize).expect("send the handle");
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        });
        let hwnd = receiver.recv().expect("the swatch thread failed");
        // Give the compositor time to put the window on screen.
        std::thread::sleep(Duration::from_millis(400));
        Swatch {
            hwnd,
            thread: Some(thread),
        }
    }
}

impl Drop for Swatch {
    fn drop(&mut self) {
        post(HWND(self.hwnd as *mut _), WM_CLOSE, 0, 0);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Opens the clipboard, retrying while another program holds it.
fn open_clipboard() -> bool {
    wait_for(Duration::from_secs(2), || {
        // SAFETY: closed by the callers right after use.
        unsafe { OpenClipboard(None) }.ok()
    })
    .is_some()
}

/// Empties the clipboard and returns its sequence number.
pub fn clear_clipboard() -> u32 {
    assert!(open_clipboard(), "cannot open the clipboard");
    // SAFETY: the clipboard is open.
    unsafe {
        let _ = EmptyClipboard();
        let _ = CloseClipboard();
        GetClipboardSequenceNumber()
    }
}

/// An image read from `CF_DIB`: size and `(r, g, b)` pixels in top-down order.
pub struct DibImage {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<(u8, u8, u8)>,
}

/// Waits until the clipboard holds a bitmap and returns it.
pub fn wait_for_clipboard_image(timeout: Duration) -> Option<DibImage> {
    wait_for(timeout, || {
        // SAFETY: plain query.
        if unsafe { IsClipboardFormatAvailable(u32::from(CF_DIB.0)) }.is_err() {
            return None;
        }
        read_clipboard_dib()
    })
}

fn read_clipboard_dib() -> Option<DibImage> {
    if !open_clipboard() {
        return None;
    }
    // SAFETY: the clipboard is open; the global block is only read while locked.
    let bytes = unsafe {
        let data = GetClipboardData(u32::from(CF_DIB.0))
            .ok()
            .and_then(|handle| {
                let block = windows::Win32::Foundation::HGLOBAL(handle.0);
                let size = GlobalSize(block);
                let ptr = GlobalLock(block);
                if ptr.is_null() {
                    return None;
                }
                let copy = std::slice::from_raw_parts(ptr.cast::<u8>(), size).to_vec();
                let _ = GlobalUnlock(block);
                Some(copy)
            });
        let _ = CloseClipboard();
        data?
    };
    parse_dib(&bytes)
}

fn parse_dib(bytes: &[u8]) -> Option<DibImage> {
    let int = |at: usize| -> Option<i64> {
        let raw: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
        Some(i64::from(i32::from_le_bytes(raw)))
    };
    let header = int(0)?;
    let (width, height) = (int(4)?, int(8)?);
    let bits = u16::from_le_bytes(bytes.get(14..16)?.try_into().ok()?);
    if header < 40 || width <= 0 || height == 0 || !(bits == 24 || bits == 32) {
        return None;
    }
    let (width, bottom_up, rows) = (width as usize, height > 0, height.unsigned_abs() as usize);
    let pixel = usize::from(bits / 8);
    let stride = (width * usize::from(bits)).div_ceil(32) * 4;
    let pixels = bytes.get(header as usize..)?;
    let mut rgb = Vec::with_capacity(width * rows);
    for row in 0..rows {
        let source = if bottom_up { rows - 1 - row } else { row };
        let line = pixels.get(source * stride..source * stride + width * pixel)?;
        rgb.extend(line.chunks_exact(pixel).map(|p| (p[2], p[1], p[0])));
    }
    Some(DibImage {
        width,
        height: rows,
        rgb,
    })
}

/// Writes a white bitmap with black `text` to `path` (24 bit BMP) for the OCR tests.
pub fn write_text_bmp(path: &Path, text: &str, height: i32) -> (i32, i32) {
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, GdiFlush,
        GetTextExtentPoint32W, SelectObject, SetBkColor, SetTextColor, TextOutW, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, CLEARTYPE_QUALITY, DIB_RGB_COLORS, FW_BOLD, HGDIOBJ,
    };
    let wide_text: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: GDI calls on resources created and released in this block; the DIB section memory
    // is only read after GdiFlush and while the bitmap is alive.
    unsafe {
        let dc = CreateCompatibleDC(None);
        let font = CreateFontW(
            height,
            0,
            0,
            0,
            FW_BOLD.0 as i32,
            0,
            0,
            0,
            Default::default(),
            Default::default(),
            Default::default(),
            CLEARTYPE_QUALITY,
            Default::default(),
            w!("Arial"),
        );
        let old_font = SelectObject(dc, HGDIOBJ(font.0));
        let mut extent = Default::default();
        let _ = GetTextExtentPoint32W(dc, &wide_text, &mut extent);
        let margin = height / 2;
        let (width, rows) = (extent.cx + 2 * margin, extent.cy + 2 * margin);

        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: rows,
                biPlanes: 1,
                biBitCount: 24,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap =
            CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).expect("DIB");
        let old_bitmap = SelectObject(dc, HGDIOBJ(bitmap.0));
        SetBkColor(dc, COLORREF(0x00FF_FFFF));
        SetTextColor(dc, COLORREF(0));
        // Paint the background white, then the text.
        std::ptr::write_bytes(
            bits.cast::<u8>(),
            0xFF,
            ((width * 3 + 3) / 4 * 4 * rows) as usize,
        );
        let _ = TextOutW(dc, margin, margin, &wide_text);
        let _ = GdiFlush();

        let stride = ((width * 3 + 3) / 4 * 4) as usize;
        let pixels = std::slice::from_raw_parts(bits.cast::<u8>(), stride * rows as usize);
        let mut file = Vec::with_capacity(54 + pixels.len());
        file.extend_from_slice(b"BM");
        file.extend_from_slice(&((54 + pixels.len()) as u32).to_le_bytes());
        file.extend_from_slice(&[0; 4]);
        file.extend_from_slice(&54u32.to_le_bytes());
        file.extend_from_slice(&40u32.to_le_bytes());
        file.extend_from_slice(&width.to_le_bytes());
        file.extend_from_slice(&rows.to_le_bytes());
        file.extend_from_slice(&1u16.to_le_bytes());
        file.extend_from_slice(&24u16.to_le_bytes());
        file.extend_from_slice(&[0; 24]);
        file.extend_from_slice(pixels);
        std::fs::write(path, file).expect("cannot write the bitmap");

        SelectObject(dc, old_bitmap);
        SelectObject(dc, old_font);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteObject(HGDIOBJ(font.0));
        let _ = DeleteDC(dc);
        (width, rows)
    }
}
