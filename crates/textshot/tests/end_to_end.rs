//! End-to-end tests: they start the real `textshot.exe` and drive it with window messages.
//!
//! Each test runs its own instance (`--config-dir` in the temp directory) next to a TextShot the
//! user may be running, and only posts messages to windows of that instance: no keystrokes or
//! clicks reach other programs. Tests that show windows briefly flash the capture overlay and a
//! tray icon. They skip themselves without an interactive desktop.
//!
//! The two tests that read the screenshot back from the clipboard replace the clipboard content
//! and therefore only run on request: `cargo test -p textshot --test end_to_end -- --ignored`.

#![cfg(windows)]

mod common;

use std::time::Duration;

use common::*;
use windows::Win32::UI::WindowsAndMessaging::{WM_CLOSE, WM_LBUTTONUP, WM_RBUTTONUP};

const SECOND: Duration = Duration::from_secs(1);

#[test]
fn version_and_help_are_printed_to_the_console() {
    let version = run_cli(None, &["--version"]);
    assert!(version.status.success());
    let text = String::from_utf8_lossy(&version.stdout);
    assert!(
        text.starts_with("textshot ") && text.contains(env!("CARGO_PKG_VERSION")),
        "unexpected version output: {text:?}"
    );

    let help = run_cli(None, &["--help"]);
    assert!(help.status.success());
    let text = String::from_utf8_lossy(&help.stdout);
    for option in ["--capture", "--quit", "--config-dir", "ocr"] {
        assert!(text.contains(option), "the help does not mention {option}");
    }
}

#[test]
fn unknown_arguments_are_rejected_with_exit_code_2() {
    let output = run_cli(None, &["--no-such-option"]);
    assert_eq!(output.status.code(), Some(2));
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(
        text.contains("unknown argument `--no-such-option`"),
        "unexpected error output: {text:?}"
    );

    // An OCR option outside of the `ocr` command is a mistake, not something to ignore.
    assert_eq!(run_cli(None, &["--lang", "en-US"]).status.code(), Some(2));
    assert_eq!(run_cli(None, &["ocr"]).status.code(), Some(2));
}

#[test]
fn ocr_command_reads_text_from_an_image_file() {
    let dir = std::env::temp_dir().join(format!("textshot-e2e-ocr-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let languages = run_cli(Some(&dir), &["ocr", "--list-languages"]);
    assert!(languages.status.success(), "listing the languages failed");
    if languages.stdout.iter().all(u8::is_ascii_whitespace) {
        eprintln!("skipped: no Windows OCR language is installed");
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }

    let image = dir.join("text.bmp");
    write_text_bmp(&image, "HELLO WORLD", 48);
    let output = run_cli(Some(&dir), &["ocr", image.to_str().unwrap()]);
    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        output.status.success(),
        "ocr failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8_lossy(&output.stdout).to_uppercase();
    assert!(
        text.contains("HELLO") && text.contains("WORLD"),
        "unexpected OCR result: {text:?}"
    );
}

#[test]
fn starts_in_the_tray_and_quits_on_request() {
    let Some(desktop) = desktop() else { return };
    let mut app = Instance::start(&desktop, &test_config());
    assert!(app.log().contains("is running"), "log:\n{}", app.log());

    let output = app.cli(&["--quit"]);
    assert!(output.status.success());
    assert!(
        wait_for(Duration::from_secs(5), || (!app.is_running()).then_some(())).is_some(),
        "the instance did not quit:\n{}",
        app.log()
    );
}

#[test]
fn quit_without_a_running_instance_does_nothing() {
    let dir = std::env::temp_dir().join(format!("textshot-e2e-quit-{}", std::process::id()));
    let output = run_cli(Some(&dir), &["--quit", "--verbose"]);
    assert!(output.status.success());
    let log = std::fs::read_to_string(dir.join("textshot.log")).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(log.contains("no running instance to quit"), "log:\n{log}");
}

#[test]
fn a_second_launch_leaves_the_running_instance_alone() {
    let Some(desktop) = desktop() else { return };
    let mut app = Instance::start(&desktop, &test_config());
    let main = app.main_window().unwrap();

    let output = app.cli(&[]);
    assert!(output.status.success());
    assert!(app.log().contains("TextShot is already running"));
    assert!(app.is_running());
    assert_eq!(app.main_window(), Some(main));
    assert!(app.overlay().is_none());
}

#[test]
fn capture_flag_opens_the_overlay_in_the_running_instance() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());

    let output = app.cli(&["--capture"]);
    assert!(output.status.success());
    let overlay = app.wait_for_overlay(5 * SECOND);
    assert!(covers_virtual_screen(overlay));
    app.cancel_overlay(overlay);
}

#[test]
fn instances_with_different_config_directories_run_side_by_side() {
    let Some(desktop) = desktop() else { return };
    let mut first = Instance::start(&desktop, &test_config());
    let mut second = Instance::start(&desktop, &test_config_with_keys(3));
    assert_ne!(first.pid(), second.pid());

    // Each one only answers to its own command line.
    second.cli(&["--capture"]);
    let overlay = second.wait_for_overlay(5 * SECOND);
    assert!(first.overlay().is_none());
    second.cancel_overlay(overlay);

    first.cli(&["--quit"]);
    assert!(wait_for(5 * SECOND, || (!first.is_running()).then_some(())).is_some());
    assert!(second.is_running());
}

#[test]
fn every_way_to_start_a_capture_opens_a_topmost_overlay() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());

    type Trigger = fn(&Instance);
    let triggers: [(&str, Trigger); 3] = [
        ("menu command", |a| a.post_command(ID_CAPTURE)),
        ("global hotkey", |a| a.post_hotkey(HOTKEY_MAKE_SCREENSHOT)),
        ("tray icon click", |a| a.post_tray(WM_LBUTTONUP)),
    ];
    for (name, trigger) in triggers {
        trigger(&app);
        let overlay = app.wait_for_overlay(5 * SECOND);
        assert!(
            covers_virtual_screen(overlay),
            "{name}: wrong overlay bounds"
        );
        app.cancel_overlay(overlay);
    }
    assert_eq!(app.log_count("overlay ready"), 3, "log:\n{}", app.log());
}

#[test]
fn the_overlay_is_closed_by_escape_right_click_and_wm_close() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());

    app.post_command(ID_CAPTURE);
    app.cancel_overlay(app.wait_for_overlay(5 * SECOND));

    app.post_command(ID_CAPTURE);
    let overlay = app.wait_for_overlay(5 * SECOND);
    post(overlay, WM_RBUTTONUP, 0, 0);
    assert!(app.overlay_is_gone(5 * SECOND), "right click: still open");

    app.post_command(ID_CAPTURE);
    let overlay = app.wait_for_overlay(5 * SECOND);
    post(overlay, WM_CLOSE, 0, 0);
    assert!(app.overlay_is_gone(5 * SECOND), "WM_CLOSE: still open");

    // The tray process lives on after every one of them.
    assert!(app.main_window().is_some());
}

#[test]
fn the_overlay_appears_within_the_time_budget() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());

    // The first capture may create the graphics devices lazily; the later ones must not.
    for _ in 0..3 {
        app.post_command(ID_CAPTURE);
        app.cancel_overlay(app.wait_for_overlay(5 * SECOND));
    }
    let ready = app.overlay_ready_time().expect("no `overlay ready` line");
    let captured = app.capture_time().expect("no `captured` line");
    assert!(ready < OVERLAY_BUDGET, "overlay took {ready:?}");
    assert!(captured < OVERLAY_BUDGET, "capture took {captured:?}");
}

#[test]
fn with_prewarming_the_devices_are_created_at_startup_only() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());
    assert_eq!(app.log_count("graphics devices created"), 1);

    for _ in 0..2 {
        app.post_command(ID_CAPTURE);
        app.cancel_overlay(app.wait_for_overlay(5 * SECOND));
    }
    assert_eq!(app.log_count("graphics devices created"), 1);
}

#[test]
fn without_prewarming_the_devices_are_released_after_every_capture() {
    let Some(desktop) = desktop() else { return };
    let mut cfg = test_config();
    cfg.general.prewarm = false;
    let app = Instance::start(&desktop, &cfg);
    assert_eq!(app.log_count("graphics devices created"), 0);

    for _ in 0..2 {
        app.post_command(ID_CAPTURE);
        app.cancel_overlay(app.wait_for_overlay(5 * SECOND));
    }
    assert_eq!(app.log_count("graphics devices created"), 2);

    // The last screenshot survives in system memory.
    app.post_command(ID_LAST);
    app.cancel_overlay(app.wait_for_overlay(5 * SECOND));
    assert_eq!(app.log_count("captured "), 2, "log:\n{}", app.log());
}

#[test]
fn the_last_screenshot_can_be_opened_again() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());

    app.post_command(ID_CAPTURE);
    app.cancel_overlay(app.wait_for_overlay(5 * SECOND));

    app.post_command(ID_LAST);
    app.cancel_overlay(app.wait_for_overlay(5 * SECOND));
    app.post_hotkey(HOTKEY_LAST_SCREENSHOT);
    app.cancel_overlay(app.wait_for_overlay(5 * SECOND));
    // Showing it again does not take a new picture.
    assert_eq!(app.log_count("captured "), 1, "log:\n{}", app.log());
}

#[test]
#[ignore = "replaces the clipboard content"]
fn the_full_screen_hotkey_puts_the_whole_screen_on_the_clipboard() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());
    clear_clipboard();

    app.post_hotkey(HOTKEY_FULL_SCREENSHOT);
    let image = wait_for_clipboard_image(10 * SECOND)
        .unwrap_or_else(|| panic!("no image on the clipboard:\n{}", app.log()));

    let (_, _, width, height) = virtual_screen();
    assert_eq!(
        (image.width, image.height),
        (width as usize, height as usize)
    );
}

#[test]
#[ignore = "replaces the clipboard content"]
fn a_selection_is_copied_to_the_clipboard_pixel_exact() {
    let Some(desktop) = desktop() else { return };
    let mut cfg = test_config();
    // Plain key: the overlay reads Ctrl/Alt/Shift from the real keyboard state, which posted
    // messages do not change.
    cfg.hotkeys.capture.screenshot_to_clipboard = "F2".parse().unwrap();
    let app = Instance::start(&desktop, &cfg);

    let (left, top, _, _) = virtual_screen();
    let color = (12, 200, 99);
    let _swatch = Swatch::show((left + 100, top + 100, 300, 200), color);
    clear_clipboard();

    app.post_command(ID_CAPTURE);
    let overlay = app.wait_for_overlay(5 * SECOND);
    // The corners are inside the swatch and the selection includes both of them.
    app.drag_selection(overlay, (left + 150, top + 150), (left + 249, top + 229));
    post(
        overlay,
        windows::Win32::UI::WindowsAndMessaging::WM_KEYDOWN,
        0x71,
        0,
    );

    let image = wait_for_clipboard_image(10 * SECOND)
        .unwrap_or_else(|| panic!("no image on the clipboard:\n{}", app.log()));
    assert_eq!((image.width, image.height), (100, 80));
    let wrong = image.rgb.iter().filter(|p| **p != color).count();
    assert_eq!(wrong, 0, "{wrong} pixels differ from {color:?}");
}
