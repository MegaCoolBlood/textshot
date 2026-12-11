//! End-to-end tests: they start the real `textshot.exe` and drive it with window messages.
//!
//! Each test runs its own instance (`--config-dir` in the temp directory) next to a TextShot the
//! user may be running, and only posts messages to windows of that instance: no keystrokes or
//! clicks reach other programs. Tests that show windows briefly flash the capture overlay and a
//! tray icon. They skip themselves without an interactive desktop.
//!
//! The tests that read the screenshot back from the clipboard replace the clipboard content
//! and therefore only run on request: `cargo test -p textshot --test end_to_end -- --ignored`.

#![cfg(windows)]

mod common;

use std::time::Duration;

use common::*;
use textshot_core::config::{Config, UpdateMode};
use textshot_core::geometry::PointI;
use textshot_core::layers::LayerButton;
use windows::Win32::UI::WindowsAndMessaging::{WM_CLOSE, WM_LBUTTONUP, WM_TIMER};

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
fn the_file_properties_show_the_version_from_cargo_toml() {
    let resource = version_resource(std::path::Path::new(env!("CARGO_BIN_EXE_textshot")));
    let numbers = format!(
        "{}.{}.{}.0",
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH")
    );
    assert_eq!(resource.fixed, numbers);
    assert_eq!(resource.file, env!("CARGO_PKG_VERSION"));
    assert_eq!(resource.product, env!("CARGO_PKG_VERSION"));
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
fn the_overlay_is_closed_by_escape_and_wm_close_but_not_by_the_right_button() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());

    app.post_command(ID_CAPTURE);
    app.cancel_overlay(app.wait_for_overlay(5 * SECOND));

    // The right button used to cancel the capture and with it every drawing.
    app.post_command(ID_CAPTURE);
    let overlay = app.wait_for_overlay(5 * SECOND);
    app.right_click(overlay);
    assert!(
        !app.overlay_is_gone(SECOND / 2),
        "right click closed the overlay"
    );
    assert_eq!(app.overlay(), Some(overlay));
    app.cancel_overlay(overlay);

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

/// Draws a block with the Block tool and switches back to the Select tool, the way a user
/// presses Tab through the tool list.
fn draw_block(
    app: &Instance,
    overlay: windows::Win32::Foundation::HWND,
    from: (i32, i32),
    to: (i32, i32),
) {
    draw_shape(app, overlay, TABS_TO_BLOCK, from, to);
}

/// Draws with the tool that is `tabs` presses of Tab away from the Select tool, then goes back
/// to the Select tool.
fn draw_shape(
    app: &Instance,
    overlay: windows::Win32::Foundation::HWND,
    tabs: usize,
    from: (i32, i32),
    to: (i32, i32),
) {
    for _ in 0..tabs {
        app.press_key(overlay, VK_TAB);
    }
    app.drag(overlay, from, to);
    for _ in 0..TOOL_COUNT - tabs {
        app.press_key(overlay, VK_TAB);
    }
}

#[test]
fn a_drawn_annotation_is_moved_with_the_mouse_and_the_arrow_keys() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());
    let (left, top, _, _) = virtual_screen();

    app.post_command(ID_CAPTURE);
    let overlay = app.wait_for_overlay(5 * SECOND);
    app.drag_selection(overlay, (left + 100, top + 100), (left + 299, top + 249));
    draw_block(
        &app,
        overlay,
        (left + 150, top + 150),
        (left + 179, top + 169),
    );

    // Grabbed inside the block and dropped 30 px right and 10 px down.
    app.drag(overlay, (left + 160, top + 160), (left + 190, top + 170));
    app.wait_for_log("moved annotation 1 by (30, 10) with the mouse");

    // The moved block stays picked, so the arrow keys move it, not the selection.
    app.press_key(overlay, VK_RIGHT);
    app.wait_for_log("with the keyboard");

    // The first Esc only drops the pick, the second one cancels the capture.
    app.press_key(overlay, VK_ESCAPE);
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        app.overlay().is_some(),
        "Esc closed the overlay:\n{}",
        app.log()
    );
    app.cancel_overlay(overlay);
}

#[test]
fn a_press_beside_an_annotation_does_not_move_it() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());
    let (left, top, _, _) = virtual_screen();

    app.post_command(ID_CAPTURE);
    let overlay = app.wait_for_overlay(5 * SECOND);
    app.drag_selection(overlay, (left + 100, top + 100), (left + 299, top + 249));
    draw_block(
        &app,
        overlay,
        (left + 150, top + 150),
        (left + 179, top + 169),
    );

    // Far from the block: this drags the selection, as before.
    app.drag(overlay, (left + 250, top + 220), (left + 260, top + 225));
    app.press_key(overlay, VK_RIGHT);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(app.log_count("moved annotation"), 0, "log:\n{}", app.log());
    app.cancel_overlay(overlay);
}

#[test]
#[ignore = "replaces the clipboard content"]
fn a_moved_annotation_is_exported_at_its_new_place() {
    let Some(desktop) = desktop() else { return };
    let mut cfg = test_config();
    cfg.hotkeys.capture.screenshot_to_clipboard = "F2".parse().unwrap();
    let app = Instance::start(&desktop, &cfg);

    let (left, top, _, _) = virtual_screen();
    let green = (12, 200, 99);
    let red = (255, 0, 0);
    let _swatch = Swatch::show((left + 100, top + 100, 300, 200), green);
    clear_clipboard();

    app.post_command(ID_CAPTURE);
    let overlay = app.wait_for_overlay(5 * SECOND);
    // The image is 100x80 pixels; the selection starts at screen (150, 150).
    app.drag_selection(overlay, (left + 150, top + 150), (left + 249, top + 229));
    // A 20x20 red block at image (30, 20) ...
    draw_block(
        &app,
        overlay,
        (left + 180, top + 170),
        (left + 199, top + 189),
    );
    // ... moved by (30, 10).
    app.drag(overlay, (left + 190, top + 180), (left + 220, top + 190));
    app.wait_for_log("moved annotation 1 by (30, 10) with the mouse");
    app.press_key(overlay, 0x71);

    let image = wait_for_clipboard_image(10 * SECOND)
        .unwrap_or_else(|| panic!("no image on the clipboard:\n{}", app.log()));
    assert_eq!((image.width, image.height), (100, 80));
    let block = |x: usize, y: usize| (60..80).contains(&x) && (30..50).contains(&y);
    let wrong = image
        .rgb
        .iter()
        .enumerate()
        .filter(|(i, p)| **p != if block(i % 100, i / 100) { red } else { green })
        .count();
    assert_eq!(
        wrong, 0,
        "{wrong} pixels are not where the block was moved to"
    );
}

#[test]
fn a_picked_annotation_is_deleted_with_the_delete_key() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());
    let (left, top, _, _) = virtual_screen();

    app.post_command(ID_CAPTURE);
    let overlay = app.wait_for_overlay(5 * SECOND);
    app.drag_selection(overlay, (left + 100, top + 100), (left + 299, top + 249));
    draw_block(
        &app,
        overlay,
        (left + 150, top + 150),
        (left + 179, top + 169),
    );

    // Nothing is picked yet, so Delete does nothing.
    app.press_key(overlay, VK_DELETE);
    app.click(overlay, (left + 160, top + 160));
    app.press_key(overlay, VK_DELETE);
    app.wait_for_log("deleted annotation 1");

    // The block is gone: a second Delete has nothing to remove.
    app.press_key(overlay, VK_DELETE);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        app.log_count("deleted annotation"),
        1,
        "log:\n{}",
        app.log()
    );
    app.cancel_overlay(overlay);
}

#[test]
fn a_picked_annotation_is_duplicated_and_the_copy_is_picked() {
    let Some(desktop) = desktop() else { return };
    let mut cfg = test_config();
    // Posted messages carry no modifier state, so the test uses a plain key for Ctrl+D.
    cfg.hotkeys.capture.duplicate_annotation = "F3".parse().unwrap();
    let app = Instance::start(&desktop, &cfg);
    let (left, top, _, _) = virtual_screen();

    app.post_command(ID_CAPTURE);
    let overlay = app.wait_for_overlay(5 * SECOND);
    app.drag_selection(overlay, (left + 100, top + 100), (left + 299, top + 249));
    draw_block(
        &app,
        overlay,
        (left + 150, top + 150),
        (left + 179, top + 169),
    );

    app.click(overlay, (left + 160, top + 160));
    app.press_key(overlay, VK_F3);
    app.wait_for_log("duplicated annotation 1 as 2");

    // The copy is the picked one, so the next duplicate is a copy of the copy.
    app.press_key(overlay, VK_F3);
    app.wait_for_log("duplicated annotation 2 as 3");
    // The first Esc drops the pick, the second one cancels the capture.
    app.press_key(overlay, VK_ESCAPE);
    app.cancel_overlay(overlay);
}

#[test]
fn the_stacking_order_is_changed_with_home_page_up_page_down_and_end() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());
    let (left, top, _, _) = virtual_screen();

    app.post_command(ID_CAPTURE);
    let overlay = app.wait_for_overlay(5 * SECOND);
    app.drag_selection(overlay, (left + 100, top + 100), (left + 299, top + 249));
    for x in [110, 160, 210] {
        draw_block(
            &app,
            overlay,
            (left + x, top + 150),
            (left + x + 29, top + 169),
        );
    }

    // Nothing is picked yet, so the keys do nothing; drawing 1 is at the back.
    app.press_key(overlay, VK_HOME);
    app.click(overlay, (left + 120, top + 160));
    app.press_key(overlay, VK_END);
    app.press_key(overlay, VK_PRIOR);
    app.wait_for_log("reordered annotation 1 from 0 to 1");
    assert_eq!(
        app.log_count("reordered annotation"),
        1,
        "log:\n{}",
        app.log()
    );

    // The messages are handled in order, so every line is the answer to its key.
    app.press_key(overlay, VK_HOME);
    app.wait_for_log("reordered annotation 1 from 1 to 2");
    app.press_key(overlay, VK_NEXT);
    app.wait_for_log("reordered annotation 1 from 2 to 1");
    app.press_key(overlay, VK_END);
    app.wait_for_log("reordered annotation 1 from 1 to 0");
    assert_eq!(
        app.log_count("reordered annotation"),
        4,
        "log:\n{}",
        app.log()
    );
    app.press_key(overlay, VK_ESCAPE);
    app.cancel_overlay(overlay);
}

#[test]
fn a_handle_of_a_picked_block_reshapes_it() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());
    let (left, top, _, _) = virtual_screen();

    app.post_command(ID_CAPTURE);
    let overlay = app.wait_for_overlay(5 * SECOND);
    app.drag_selection(overlay, (left + 100, top + 100), (left + 299, top + 249));
    draw_block(
        &app,
        overlay,
        (left + 150, top + 150),
        (left + 179, top + 169),
    );

    // The press picks the block, the next one grabs its bottom right corner.
    app.click(overlay, (left + 160, top + 160));
    app.drag(overlay, (left + 179, top + 169), (left + 209, top + 199));
    app.wait_for_log("reshaped annotation 1 with the mouse");
    assert_eq!(app.log_count("moved annotation"), 0, "log:\n{}", app.log());
    app.press_key(overlay, VK_ESCAPE);
    app.cancel_overlay(overlay);
}

#[test]
fn a_text_is_edited_with_a_double_click_and_deleted_when_it_is_emptied() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());
    let (left, top, _, _) = virtual_screen();

    app.post_command(ID_CAPTURE);
    let overlay = app.wait_for_overlay(5 * SECOND);
    app.drag_selection(overlay, (left + 100, top + 100), (left + 299, top + 249));

    // Write "Hi" with the Text tool; Esc finishes the text and keeps the tool.
    for _ in 0..TABS_TO_TEXT {
        app.press_key(overlay, VK_TAB);
    }
    app.click(overlay, (left + 150, top + 180));
    app.type_text(overlay, "Hi");
    app.press_key(overlay, VK_ESCAPE);
    app.press_key(overlay, VK_TAB);

    // The double-click opens the text again; "!" is added at its end.
    app.double_click(overlay, (left + 152, top + 180));
    app.type_text(overlay, "!");
    app.press_key(overlay, VK_ESCAPE);
    app.wait_for_log("edited text of annotation 1");

    // The edited text stays picked: Enter edits it, and nothing is left after the Backspaces.
    app.press_key(overlay, VK_RETURN);
    for _ in 0.."Hi!".len() {
        app.press_key(overlay, VK_BACK);
    }
    app.press_key(overlay, VK_ESCAPE);
    app.wait_for_log("deleted annotation 1 (its text was emptied)");
    app.cancel_overlay(overlay);
}

#[test]
fn a_picked_text_is_resized_by_dragging_a_corner_handle() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());
    let (left, top, _, _) = virtual_screen();

    app.post_command(ID_CAPTURE);
    let overlay = app.wait_for_overlay(5 * SECOND);
    app.drag_selection(overlay, (left + 100, top + 100), (left + 299, top + 249));
    for _ in 0..TABS_TO_TEXT {
        app.press_key(overlay, VK_TAB);
    }
    app.click(overlay, (left + 150, top + 180));
    app.type_text(overlay, "Text size");
    app.press_key(overlay, VK_ESCAPE);
    let bounds = app.wait_for_rect("text annotation 1 bounds ");
    app.press_key(overlay, VK_TAB);

    // Pick the text, then drag its measured bottom-right handle to increase the font size.
    app.click(overlay, (left + 155, top + 180));
    let from = on_screen(PointI::new(bounds.right, bounds.bottom));
    let to = on_screen(PointI::new(bounds.right + 20, bounds.bottom + 20));
    app.drag(overlay, from, to);
    app.wait_for_log("reshaped annotation 1 with the mouse");
    assert_eq!(
        app.log_count("reshaped annotation 1 with the mouse"),
        1,
        "one handle drag is one edit:\n{}",
        app.log()
    );
    app.press_key(overlay, VK_ESCAPE);
    app.cancel_overlay(overlay);
}

#[test]
#[ignore = "replaces the clipboard content"]
fn a_reshaped_annotation_is_exported_with_its_new_shape() {
    let Some(desktop) = desktop() else { return };
    let mut cfg = test_config();
    cfg.hotkeys.capture.screenshot_to_clipboard = "F2".parse().unwrap();
    let app = Instance::start(&desktop, &cfg);

    let (left, top, _, _) = virtual_screen();
    let green = (12, 200, 99);
    let red = (255, 0, 0);
    let _swatch = Swatch::show((left + 100, top + 100, 300, 200), green);
    clear_clipboard();

    app.post_command(ID_CAPTURE);
    let overlay = app.wait_for_overlay(5 * SECOND);
    // The image is 100x80 pixels; the selection starts at screen (150, 150).
    app.drag_selection(overlay, (left + 150, top + 150), (left + 249, top + 229));
    // A 20x20 red block at image (30, 20) ...
    draw_block(
        &app,
        overlay,
        (left + 180, top + 170),
        (left + 199, top + 189),
    );
    // ... picked, and its bottom right corner pulled by (20, 20) to image (70, 60).
    app.click(overlay, (left + 190, top + 180));
    app.drag(overlay, (left + 199, top + 189), (left + 219, top + 209));
    app.wait_for_log("reshaped annotation 1 with the mouse");
    app.press_key(overlay, VK_F2);

    let image = wait_for_clipboard_image(10 * SECOND)
        .unwrap_or_else(|| panic!("no image on the clipboard:\n{}", app.log()));
    assert_eq!((image.width, image.height), (100, 80));
    let block = |x: usize, y: usize| (30..70).contains(&x) && (20..60).contains(&y);
    let wrong = image
        .rgb
        .iter()
        .enumerate()
        .filter(|(i, p)| **p != if block(i % 100, i / 100) { red } else { green })
        .count();
    assert_eq!(wrong, 0, "{wrong} pixels are not in the reshaped block");
}

/// Waits until the log has at least `count` lines with `text`.
fn wait_for_log_count(app: &Instance, text: &str, count: usize) {
    let found = wait_for(5 * SECOND, || (app.log_count(text) >= count).then_some(()));
    assert!(
        found.is_some(),
        "fewer than {count} x `{text}` in the log after 5 s:\n{}",
        app.log()
    );
}

/// Waits until the configuration file of `app` contains `text`. It is written after the overlay
/// is gone, when the capture hands its settings back.
fn wait_for_config(app: &Instance, text: &str) {
    let found = wait_for(5 * SECOND, || {
        let file = std::fs::read_to_string(app.dir.join("config.toml")).ok()?;
        file.contains(text).then_some(())
    });
    assert!(
        found.is_some(),
        "no `{text}` in config.toml after 5 s:\n{}",
        app.log()
    );
}

#[test]
fn the_list_of_drawings_comes_back_as_the_last_capture_left_it() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());
    let (left, top, _, _) = virtual_screen();
    let capture = || {
        app.post_command(ID_CAPTURE);
        let overlay = app.wait_for_overlay(5 * SECOND);
        app.drag_selection(overlay, (left + 100, top + 100), (left + 299, top + 249));
        overlay
    };

    // It starts closed; open it and leave the capture.
    let overlay = capture();
    app.press_key(overlay, VK_L);
    wait_for_log_count(&app, "list of drawings at ", 1);
    app.cancel_overlay(overlay);
    wait_for_config(&app, "layers_open = true");

    // The next capture shows it without a key; close it again and leave.
    let overlay = capture();
    wait_for_log_count(&app, "list of drawings at ", 2);
    app.press_key(overlay, VK_L);
    app.wait_for_log("list of drawings hidden");
    app.cancel_overlay(overlay);
    wait_for_config(&app, "layers_open = false");

    // Closed again: the key opens it, it does not close it.
    let overlay = capture();
    app.press_key(overlay, VK_L);
    wait_for_log_count(&app, "list of drawings shown", 2);
    wait_for_log_count(&app, "list of drawings at ", 3);
    assert_eq!(
        app.log_count("list of drawings hidden"),
        1,
        "log:\n{}",
        app.log()
    );
    app.cancel_overlay(overlay);
}

#[test]
fn the_list_of_drawings_picks_and_deletes_drawings() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());
    let (left, top, _, _) = virtual_screen();

    app.post_command(ID_CAPTURE);
    let overlay = app.wait_for_overlay(5 * SECOND);
    app.drag_selection(overlay, (left + 100, top + 100), (left + 299, top + 249));
    for x in [150, 200] {
        draw_block(
            &app,
            overlay,
            (left + x, top + 150),
            (left + x + 29, top + 169),
        );
    }

    app.press_key(overlay, VK_L);
    app.wait_for_log("list of drawings shown");
    let panel = app.panel(2, 0);

    // The frontmost drawing is the top row.
    app.click(overlay, row_center(&panel, 0));
    app.wait_for_log("picked annotation 2 in the list");
    app.click(overlay, row_center(&panel, 1));
    app.wait_for_log("picked annotation 1 in the list");

    app.click(overlay, button_center(&panel, LayerButton::Delete));
    app.wait_for_log("deleted annotation 1");
    let panel = app.panel(1, 0);

    // The close button hides the list, the key shows it again.
    app.click(overlay, on_screen(panel.close.center()));
    app.wait_for_log("list of drawings hidden");
    app.press_key(overlay, VK_L);
    wait_for_log_count(&app, "list of drawings shown", 2);
    assert_eq!(app.log_count("moved annotation"), 0, "log:\n{}", app.log());
    app.press_key(overlay, VK_ESCAPE);
    app.cancel_overlay(overlay);
}

#[test]
fn the_list_of_drawings_reorders_and_duplicates_drawings() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());
    let (left, top, _, _) = virtual_screen();

    app.post_command(ID_CAPTURE);
    let overlay = app.wait_for_overlay(5 * SECOND);
    app.drag_selection(overlay, (left + 100, top + 100), (left + 299, top + 249));
    for x in [150, 200] {
        draw_block(
            &app,
            overlay,
            (left + x, top + 150),
            (left + x + 29, top + 169),
        );
    }
    app.press_key(overlay, VK_L);
    let panel = app.panel(2, 0);

    // Drawing 1 is at the back. Moving it further back does nothing, so those buttons are
    // disabled; the messages are handled in order, so the count is settled once the next
    // reordering has been logged.
    app.click(overlay, row_center(&panel, 1));
    app.wait_for_log("picked annotation 1 in the list");
    app.click(overlay, button_center(&panel, LayerButton::Lower));
    app.click(overlay, button_center(&panel, LayerButton::ToBack));
    app.click(overlay, button_center(&panel, LayerButton::ToFront));
    app.wait_for_log("reordered annotation 1 from 0 to 1");
    assert_eq!(
        app.log_count("reordered annotation"),
        1,
        "log:\n{}",
        app.log()
    );

    app.click(overlay, button_center(&panel, LayerButton::ToBack));
    wait_for_log_count(&app, "reordered annotation 1 from 1 to 0", 1);
    app.click(overlay, button_center(&panel, LayerButton::Raise));
    wait_for_log_count(&app, "reordered annotation 1 from 0 to 1", 2);
    app.click(overlay, button_center(&panel, LayerButton::Lower));
    wait_for_log_count(&app, "reordered annotation 1 from 1 to 0", 2);

    // Dragging the top row (drawing 2) below the last row sends it to the back.
    let below = panel.row_rect(1).expect("row 1 is visible").bottom - 2;
    let from = row_center(&panel, 0);
    app.drag(overlay, from, (from.0, top + below));
    app.wait_for_log("reordered annotation 2 from 1 to 0");

    // The dragged drawing stays picked; the button duplicates it and the copy is on top.
    app.click(overlay, button_center(&panel, LayerButton::Duplicate));
    app.wait_for_log("duplicated annotation 2 as 3");
    let panel = app.panel(3, 0);
    app.click(overlay, row_center(&panel, 0));
    app.wait_for_log("picked annotation 3 in the list");
    app.press_key(overlay, VK_ESCAPE);
    app.cancel_overlay(overlay);
}

#[test]
fn a_text_is_edited_with_a_double_click_on_its_row_in_the_list_of_drawings() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());
    let (left, top, _, _) = virtual_screen();

    app.post_command(ID_CAPTURE);
    let overlay = app.wait_for_overlay(5 * SECOND);
    app.drag_selection(overlay, (left + 100, top + 100), (left + 299, top + 249));
    draw_block(
        &app,
        overlay,
        (left + 200, top + 150),
        (left + 229, top + 169),
    );
    for _ in 0..TABS_TO_TEXT {
        app.press_key(overlay, VK_TAB);
    }
    app.click(overlay, (left + 150, top + 180));
    app.type_text(overlay, "Hi");
    app.press_key(overlay, VK_ESCAPE);
    app.press_key(overlay, VK_TAB);

    // The text (drawing 2) is in front, the block (drawing 1) behind it.
    app.press_key(overlay, VK_L);
    let panel = app.panel(2, 0);

    // A double-click on the block only picks it: there is no text to edit.
    app.double_click(overlay, row_center(&panel, 1));
    app.wait_for_log("picked annotation 1 in the list");

    // On the row of the text it opens the text again; "!" is added at its end.
    app.double_click(overlay, row_center(&panel, 0));
    app.type_text(overlay, "!");
    app.press_key(overlay, VK_ESCAPE);
    app.wait_for_log("edited text of annotation 2");
    assert_eq!(app.log_count("edited text"), 1, "log:\n{}", app.log());

    app.press_key(overlay, VK_ESCAPE);
    app.cancel_overlay(overlay);
}

#[test]
fn a_long_list_of_drawings_scrolls_with_the_wheel_and_the_scrollbar() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());
    let (left, top, _, _) = virtual_screen();

    app.post_command(ID_CAPTURE);
    let overlay = app.wait_for_overlay(5 * SECOND);
    app.drag_selection(overlay, (left + 100, top + 100), (left + 299, top + 249));
    for i in 0..12 {
        let (x, y) = (110 + (i % 6) * 30, 110 + (i / 6) * 40);
        draw_block(
            &app,
            overlay,
            (left + x, top + y),
            (left + x + 19, top + y + 19),
        );
    }
    app.press_key(overlay, VK_L);
    let panel = app.panel(12, 0);
    let last = 12 - panel.slots;
    assert!(panel.thumb.is_some(), "12 drawings need a scrollbar");

    // One notch scrolls three rows, but never past the last one.
    app.wheel(overlay, on_screen(panel.list.center()), -1);
    let panel = app.panel(12, 3.min(last));

    // Dragging the thumb to the top of its track shows the first row again.
    let (thumb, track) = (panel.thumb.unwrap(), panel.track.unwrap());
    let start = thumb.center();
    app.drag(
        overlay,
        on_screen(start),
        on_screen(PointI::new(start.x, track.top)),
    );
    app.panel(12, 0);
    app.cancel_overlay(overlay);
}

#[test]
#[ignore = "replaces the clipboard content"]
fn reordering_in_the_list_of_drawings_changes_the_exported_image() {
    let Some(desktop) = desktop() else { return };
    let mut cfg = test_config();
    cfg.hotkeys.capture.screenshot_to_clipboard = "F2".parse().unwrap();
    let app = Instance::start(&desktop, &cfg);

    let (left, top, _, _) = virtual_screen();
    let green = (12, 200, 99);
    let red = (255, 0, 0);
    let _swatch = Swatch::show((left + 100, top + 100, 300, 200), green);

    // A red block, then a pixelated area over its right edge (the image starts at screen
    // (150, 150)). Where the pixelation is in front, it mixes red and green; behind the block it
    // has nothing to mix and the block stays sharp.
    let export = |pixelation_to_back: bool| {
        clear_clipboard();
        app.post_command(ID_CAPTURE);
        let overlay = app.wait_for_overlay(5 * SECOND);
        app.drag_selection(overlay, (left + 150, top + 150), (left + 249, top + 229));
        draw_block(
            &app,
            overlay,
            (left + 172, top + 172),
            (left + 206, top + 199),
        );
        draw_shape(
            &app,
            overlay,
            TABS_TO_PIXELATE,
            (left + 193, top + 183),
            (left + 232, top + 222),
        );
        if pixelation_to_back {
            app.press_key(overlay, VK_L);
            let panel = app.panel(2, 0);
            app.click(overlay, row_center(&panel, 0));
            app.click(overlay, button_center(&panel, LayerButton::ToBack));
            wait_for_log_count(&app, "reordered annotation 2 from 1 to 0", 1);
        }
        app.press_key(overlay, VK_F2);
        let image = wait_for_clipboard_image(10 * SECOND)
            .unwrap_or_else(|| panic!("no image on the clipboard:\n{}", app.log()));
        assert!(app.overlay_is_gone(5 * SECOND));
        let mixed = image.rgb.iter().filter(|p| **p != red && **p != green);
        (
            image.rgb.iter().filter(|p| **p == red).count(),
            mixed.count(),
        )
    };

    let (_, mixed_in_front) = export(false);
    assert!(mixed_in_front > 0, "the pixelation should blur the edge");
    let (red_pixels, mixed_behind) = export(true);
    assert_eq!(mixed_behind, 0, "the block should be sharp in front");
    assert!(red_pixels > 0, "the block is missing");
}

/// A slider of the settings flyout in screen coordinates: the middle and the right end of its
/// track, at the height of the track.
struct Track {
    middle: (i32, i32),
    right: (i32, i32),
}

/// Waits until the overlay has told where the slider named `slider` (as in the log) is.
fn slider_track(app: &Instance, slider: &str) -> Track {
    let t = app.wait_for_rect(&format!("settings slider {slider} at "));
    Track {
        middle: on_screen(t.center()),
        right: on_screen(PointI::new(t.right - 1, t.center().y)),
    }
}

/// Opens the settings flyout with a click on its toolbar button.
fn open_flyout(app: &Instance, overlay: windows::Win32::Foundation::HWND) {
    let button = app.wait_for_rect("settings button at ");
    app.click(overlay, on_screen(button.center()));
}

#[test]
fn triangle_grips_rotate_and_edit_then_move_outside_the_crop_and_back() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());
    let (left, top, _, _) = virtual_screen();
    let at = |x, y| (left + x, top + y);
    app.post_command(ID_CAPTURE);
    let overlay = app.wait_for_overlay(5 * SECOND);
    app.drag_selection(overlay, at(100, 100), at(399, 279));
    let button = app.wait_for_rect("form button at ");
    for _ in 0..2 {
        app.click(overlay, on_screen(button.center()));
    }
    app.wait_for_log("area shape: Triangle");
    draw_block(&app, overlay, at(160, 175), at(239, 214));
    app.click(overlay, at(200, 196));
    app.drag(overlay, at(200, 175), at(160, 165));
    app.wait_for_log("reshaped annotation 1 with the mouse");

    let stem = (24.0 * button.width() as f32 / 36.0).round() as i32;
    app.drag(overlay, at(200, 165 - stem), at(225 + stem, 190));
    app.wait_for_log("restyled annotation 1");
    app.press_key(overlay, VK_ESCAPE);
    // Inside the rotated, edited contour; outside the upright contour.
    app.drag(overlay, at(185, 156), at(45, 156));
    app.wait_for_log("moved annotation 1 by (-140, 0) with the mouse");
    app.press_key(overlay, VK_RIGHT);
    app.wait_for_log("moved annotation 1 by (1, 0) with the keyboard");
    app.press_key(overlay, VK_ESCAPE);
    // The entire annotation is now outside the crop; pick it again in the dimmed margin.
    app.drag(overlay, at(46, 156), at(186, 156));
    app.wait_for_log("moved annotation 1 by (140, 0) with the mouse");
    app.press_key(overlay, VK_ESCAPE);
    app.cancel_overlay(overlay);
}

#[test]
fn a_constrained_oval_and_a_rotated_triangle_can_be_grabbed_on_the_canvas() {
    const MK_CONTROL: usize = 0x0008;
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());
    let (left, top, _, _) = virtual_screen();
    let at = |x, y| (left + x, top + y);
    app.post_command(ID_CAPTURE);
    let overlay = app.wait_for_overlay(5 * SECOND);
    app.drag_selection(overlay, at(100, 100), at(399, 279));
    let button = on_screen(app.wait_for_rect("form button at ").center());
    app.click(overlay, button);
    app.wait_for_log("area shape: Oval");
    for _ in 0..TABS_TO_BLOCK {
        app.press_key(overlay, VK_TAB);
    }
    app.drag_with_flags(overlay, at(260, 140), at(309, 149), MK_CONTROL);
    for _ in TABS_TO_BLOCK..TOOL_COUNT {
        app.press_key(overlay, VK_TAB);
    }
    // Inside the circle, but below the short unconstrained ellipse.
    app.drag(overlay, at(285, 178), at(290, 178));
    app.wait_for_log("moved annotation 1 by (5, 0) with the mouse");

    app.click(overlay, button);
    app.wait_for_log("area shape: Triangle");
    draw_block(&app, overlay, at(150, 160), at(229, 179));
    app.click(overlay, at(190, 170));
    open_flyout(&app, overlay);
    let track = slider_track(&app, "Rotation");
    app.click(
        overlay,
        ((track.middle.0 + track.right.0) / 2, track.middle.1),
    );
    app.wait_for_log("restyled annotation 2");
    app.press_key(overlay, VK_ESCAPE);
    app.press_key(overlay, VK_ESCAPE);
    // Near the base after a clockwise quarter turn; outside the original triangle.
    app.drag(overlay, at(184, 145), at(192, 145));
    app.wait_for_log("moved annotation 2 by (8, 0) with the mouse");
    app.press_key(overlay, VK_ESCAPE);
    app.cancel_overlay(overlay);
}

#[test]
fn the_sliders_change_the_picked_drawing_in_one_undo_step_per_drag() {
    let Some(desktop) = desktop() else { return };
    let app = Instance::start(&desktop, &test_config());
    let (left, top, _, _) = virtual_screen();

    app.post_command(ID_CAPTURE);
    let overlay = app.wait_for_overlay(5 * SECOND);
    app.drag_selection(overlay, (left + 100, top + 100), (left + 299, top + 249));
    draw_block(
        &app,
        overlay,
        (left + 150, top + 150),
        (left + 179, top + 169),
    );

    // Nothing is picked: the slider only sets the pen.
    open_flyout(&app, overlay);
    let transparency = slider_track(&app, "Transparency");
    app.drag(overlay, transparency.middle, transparency.right);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        app.log_count("restyled annotation"),
        0,
        "log:\n{}",
        app.log()
    );

    // Esc closes the flyout, then the block is picked and the same drag restyles it.
    app.press_key(overlay, VK_ESCAPE);
    app.click(overlay, (left + 160, top + 160));
    open_flyout(&app, overlay);
    slider_track(&app, "Rotation"); // Wait for the taller, picked layout.
    let transparency = slider_track(&app, "Transparency");
    app.drag(overlay, transparency.middle, transparency.right);
    app.wait_for_log("restyled annotation 1");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        app.log_count("restyled annotation"),
        1,
        "the drag is one step:\n{}",
        app.log()
    );

    // A block has no pen width, so that slider changes nothing; the wheel on the transparency
    // slider is a step of its own (the drag left the block at 100 %, so it turns down).
    let pen_size = slider_track(&app, "PenSize");
    app.wheel(overlay, pen_size.middle, 3);
    app.wheel(overlay, transparency.middle, -3);
    wait_for_log_count(&app, "restyled annotation 1", 2);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        app.log_count("restyled annotation"),
        2,
        "log:\n{}",
        app.log()
    );

    // Closes the flyout, drops the pick and cancels the capture.
    app.press_key(overlay, VK_ESCAPE);
    app.press_key(overlay, VK_ESCAPE);
    app.cancel_overlay(overlay);
}

#[test]
#[ignore = "replaces the clipboard content"]
fn a_restyled_drawing_is_exported_with_its_new_transparency() {
    let Some(desktop) = desktop() else { return };
    let mut cfg = test_config();
    cfg.hotkeys.capture.screenshot_to_clipboard = "F2".parse().unwrap();
    let app = Instance::start(&desktop, &cfg);

    let (left, top, _, _) = virtual_screen();
    let green = (12, 200, 99);
    let red = (255, 0, 0);
    let _swatch = Swatch::show((left + 100, top + 100, 300, 200), green);

    // A red block on the green swatch; with `restyle` it is picked and made fully transparent
    // before the export, so the image is all green.
    let export = |restyle: bool| {
        clear_clipboard();
        app.post_command(ID_CAPTURE);
        let overlay = app.wait_for_overlay(5 * SECOND);
        app.drag_selection(overlay, (left + 150, top + 150), (left + 249, top + 229));
        draw_block(
            &app,
            overlay,
            (left + 172, top + 172),
            (left + 206, top + 199),
        );
        if restyle {
            app.click(overlay, (left + 190, top + 185));
            open_flyout(&app, overlay);
            let transparency = slider_track(&app, "Transparency");
            app.drag(overlay, transparency.middle, transparency.right);
            app.wait_for_log("restyled annotation 1");
            app.press_key(overlay, VK_ESCAPE);
        }
        app.press_key(overlay, VK_F2);
        let image = wait_for_clipboard_image(10 * SECOND)
            .unwrap_or_else(|| panic!("no image on the clipboard:\n{}", app.log()));
        assert!(app.overlay_is_gone(5 * SECOND));
        image.rgb.iter().filter(|p| **p == red).count()
    };

    assert!(export(false) > 0, "the block is missing");
    assert_eq!(export(true), 0, "the block is still visible");
}

/// `update.toml` of a release `version` whose program is `program`, served next to it.
fn manifest(version: &str, program: &[u8]) -> Vec<u8> {
    format!(
        "version = \"{version}\"\nurl = \"textshot.exe\"\nsha256 = \"{}\"\n",
        sha256_hex(program)
    )
    .into_bytes()
}

/// Settings of an instance that looks for updates on `server` instead of GitHub.
fn update_config(server: &FileServer, mode: UpdateMode) -> Config {
    let mut cfg = test_config();
    cfg.update.mode = mode;
    cfg.update.url = server.url("/update.toml");
    cfg
}

/// The process id in the newest "is running (pid N)" line of `log` that is not `other_than`.
fn running_pid(log: &str, other_than: u32) -> Option<u32> {
    log.lines()
        .rev()
        .filter_map(|l| {
            l.split("is running (pid ")
                .nth(1)?
                .split(')')
                .next()?
                .parse()
                .ok()
        })
        .find(|pid| *pid != other_than)
}

/// `<exe>.<suffix>`, the files an update keeps next to the program.
fn beside(exe: &std::path::Path, suffix: &str) -> std::path::PathBuf {
    let mut name = exe.as_os_str().to_owned();
    name.push(format!(".{suffix}"));
    name.into()
}

#[test]
fn an_update_replaces_the_program_and_starts_the_new_version() {
    let Some(desktop) = desktop() else { return };
    let program = std::fs::read(env!("CARGO_BIN_EXE_textshot")).unwrap();
    let mut release = program.clone();
    release.extend_from_slice(b"TextShot end-to-end update");
    let server = FileServer::start(vec![
        ("/update.toml", manifest("99.0.0", &release)),
        ("/textshot.exe", release.clone()),
    ]);
    let mut app = Instance::start_copy(&desktop, &update_config(&server, UpdateMode::Auto));
    let old_pid = app.pid();

    // The timer message the instance gets after its start delay: it downloads 99.0.0, puts it
    // in place of its program file, starts it and exits.
    post(app.main_window().unwrap(), WM_TIMER, ID_UPDATE_TIMER, 0);
    let exited = wait_for(20 * SECOND, || (!app.is_running()).then_some(()));
    assert!(
        exited.is_some(),
        "the instance did not restart:\n{}",
        app.log()
    );
    let new_pid = wait_for(20 * SECOND, || running_pid(&app.log(), old_pid))
        .unwrap_or_else(|| panic!("the new version did not start:\n{}", app.log()));
    let new = Started(new_pid);
    let log = app.log();
    assert!(
        log.contains("installed TextShot 99.0.0; restarting"),
        "{log}"
    );
    assert_eq!(server.requests(), ["/update.toml", "/textshot.exe"]);
    assert!(
        std::fs::read(&app.exe).unwrap() == release,
        "the program was not replaced"
    );
    assert!(
        !beside(&app.exe, "old").exists(),
        "the old program was not removed:\n{log}"
    );
    assert!(!beside(&app.exe, "new").exists());

    // The "new" program still reports the old version: the update is not tried again, which
    // keeps a broken release from restarting TextShot over and over.
    assert!(
        log.contains("it is not installed again automatically"),
        "{log}"
    );
    let config = std::fs::read_to_string(app.dir.join("config.toml")).unwrap();
    assert!(
        config.contains("attempted_version = \"99.0.0\""),
        "{config}"
    );
    let main = main_window_of(new.0).expect("main window of the new version");
    post(main, WM_TIMER, ID_UPDATE_TIMER, 0);
    app.wait_for_log_within("did not start as that version; skipping it", 20 * SECOND);
    assert_eq!(
        server.requests().len(),
        3,
        "the release was downloaded again"
    );
    assert!(main_window_of(new.0).is_some(), "the new version exited");
}

#[test]
fn a_download_that_does_not_match_its_checksum_is_not_installed() {
    let Some(desktop) = desktop() else { return };
    let program = std::fs::read(env!("CARGO_BIN_EXE_textshot")).unwrap();
    let mut tampered = program.clone();
    tampered.extend_from_slice(b"tampered");
    let server = FileServer::start(vec![
        ("/update.toml", manifest("99.0.0", &program)),
        ("/textshot.exe", tampered),
    ]);
    let mut app = Instance::start_copy(&desktop, &update_config(&server, UpdateMode::Auto));

    post(app.main_window().unwrap(), WM_TIMER, ID_UPDATE_TIMER, 0);
    app.wait_for_log_within("does not match its checksum", 20 * SECOND);
    assert!(app.is_running());
    assert!(
        std::fs::read(&app.exe).unwrap() == program,
        "the program was changed"
    );
    assert!(!beside(&app.exe, "old").exists() && !beside(&app.exe, "new").exists());
    let config = std::fs::read_to_string(app.dir.join("config.toml")).unwrap();
    assert!(!config.contains("99.0.0"), "{config}");
}

#[test]
fn nothing_is_installed_while_the_settings_cannot_be_saved() {
    let Some(desktop) = desktop() else { return };
    let program = std::fs::read(env!("CARGO_BIN_EXE_textshot")).unwrap();
    let mut release = program.clone();
    release.extend_from_slice(b"TextShot end-to-end update");
    let server = FileServer::start(vec![
        ("/update.toml", manifest("99.0.0", &release)),
        ("/textshot.exe", release),
    ]);
    let mut app = Instance::start_copy(&desktop, &update_config(&server, UpdateMode::Auto));
    // Without the saved version the new program could not tell that it came from this
    // attempt, and a broken release would be installed over and over.
    let config = app.dir.join("config.toml");
    let set_read_only = |read_only: bool| {
        let mut permissions = std::fs::metadata(&config).unwrap().permissions();
        permissions.set_readonly(read_only);
        std::fs::set_permissions(&config, permissions).unwrap();
    };
    set_read_only(true);

    post(app.main_window().unwrap(), WM_TIMER, ID_UPDATE_TIMER, 0);
    let refused = wait_for(20 * SECOND, || {
        app.log()
            .contains("cannot remember the version being installed")
            .then_some(())
    });
    let running = app.is_running();
    let unchanged = std::fs::read(&app.exe).unwrap() == program;
    let leftovers = beside(&app.exe, "old").exists() || beside(&app.exe, "new").exists();
    set_read_only(false);

    assert!(
        refused.is_some(),
        "the install was not refused:\n{}",
        app.log()
    );
    assert!(running, "the instance exited:\n{}", app.log());
    assert!(unchanged, "the program was changed");
    assert!(!leftovers, "files were left next to the program");
}

#[test]
fn in_notify_mode_a_new_version_is_only_reported() {
    let Some(desktop) = desktop() else { return };
    let server = FileServer::start(vec![("/update.toml", manifest("99.0.0", b"MZ"))]);
    let mut app = Instance::start(&desktop, &update_config(&server, UpdateMode::Notify));

    post(app.main_window().unwrap(), WM_TIMER, ID_UPDATE_TIMER, 0);
    app.wait_for_log_within("TextShot 99.0.0 is available", 20 * SECOND);
    assert_eq!(server.requests(), ["/update.toml"]);
    assert!(app.is_running());
}
