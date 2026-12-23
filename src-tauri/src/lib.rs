mod config;
mod history;
mod translate;
mod win;

use config::{Config, Hotkey, Hotkeys};
use history::HistoryEntry;
use serde::Serialize;
use std::{
    path::PathBuf,
    str::FromStr,
    sync::{
        atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering},
        Condvar, Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, PhysicalSize, State, WebviewWindow,
    WindowEvent, Wry,
};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;

const POPUP_LABEL: &str = "popup";
const POPUP_WIDTH: f64 = 460.0;
const POPUP_MIN_H: f64 = 120.0;
const POPUP_MAX_H: f64 = 520.0;
const SHOW_EVENT: &str = "qt://show";

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    /// Alt+T: translate selected text, falling back to clipboard text.
    Translate,
    /// Alt+Shift+T: open the widget, prefilled with clipboard text.
    Widget,
    Settings,
}

struct AppState {
    config: Mutex<Config>,
    config_path: PathBuf,
    history: Mutex<Vec<HistoryEntry>>,
    history_path: PathBuf,
    history_seq: AtomicU64,
    client: reqwest::Client,
    /// Set once the popup's frontend has booted and registered its event listener.
    ready: AtomicBool,
    /// While true, global hotkeys are unregistered so the settings UI can record them.
    recording: AtomicBool,
    hotkey_errors: Mutex<Vec<String>>,
    /// Foreground window before the popup was shown, restored when hiding with Esc.
    prev_fg: AtomicIsize,
    popup_seq: AtomicU64,
    layout_done: Mutex<u64>,
    layout_cv: Condvar,
    trigger_lock: Mutex<()>,
    autostart_item: Mutex<Option<CheckMenuItem<Wry>>>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ShowPayload {
    mode: String,
    text: String,
    auto_translate: bool,
    origin: String,
    seq: u64,
}

impl ShowPayload {
    fn new(mode: &str, text: &str, auto_translate: bool, origin: &str) -> Self {
        Self {
            mode: mode.into(),
            text: text.into(),
            auto_translate,
            origin: origin.into(),
            seq: 0,
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ConfigView {
    #[serde(flatten)]
    config: Config,
    hotkey_errors: Vec<String>,
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            spawn_action(app, Action::Widget);
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--autostart"]),
        ))
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state() != ShortcutState::Pressed {
                        return;
                    }
                    let state = app.state::<AppState>();
                    if state.recording.load(Ordering::SeqCst) {
                        return;
                    }
                    let cfg = state.config.lock().unwrap().clone();
                    let hit = |hk: &Hotkey| to_shortcut(hk).map(|s| &s == shortcut).unwrap_or(false);
                    if hit(&cfg.hotkeys.translate) {
                        spawn_action(app, Action::Translate);
                    } else if hit(&cfg.hotkeys.widget) {
                        spawn_action(app, Action::Widget);
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            frontend_ready,
            get_config,
            save_config,
            set_recording,
            hide_popup,
            start_drag,
            resize_popup,
            translate_text,
            copy_text,
            save_history_entry,
            get_history,
            delete_history,
            clear_history
        ])
        .setup(|app| {
            let config_dir = app.path().app_config_dir()?;
            let config_path = config_dir.join("config.json");
            let history_path = config_dir.join("history.json");
            let config = Config::load(&config_path);
            let history = history::load(&history_path);

            let client = reqwest::Client::builder()
                .user_agent(UA)
                .connect_timeout(Duration::from_secs(5))
                .build()?;

            app.manage(AppState {
                config: Mutex::new(config.clone()),
                config_path,
                history: Mutex::new(history),
                history_path,
                history_seq: AtomicU64::new(0),
                client,
                ready: AtomicBool::new(false),
                recording: AtomicBool::new(false),
                hotkey_errors: Mutex::new(Vec::new()),
                prev_fg: AtomicIsize::new(0),
                popup_seq: AtomicU64::new(0),
                layout_done: Mutex::new(0),
                layout_cv: Condvar::new(),
                trigger_lock: Mutex::new(()),
                autostart_item: Mutex::new(None),
            });

            // Rounded corners on Windows 11 for the undecorated popup.
            if let Some(win) = app.get_webview_window(POPUP_LABEL) {
                if let Ok(hwnd) = win.hwnd() {
                    win::apply_rounded_corners(hwnd.0 as *mut core::ffi::c_void);
                }
            }

            let handle = app.handle().clone();
            let errors = register_hotkeys(&handle, &config.hotkeys);
            *app.state::<AppState>().hotkey_errors.lock().unwrap() = errors;

            // Keep the autostart registry entry in sync with the saved config.
            let autolaunch = app.autolaunch();
            let _ = if config.autostart {
                autolaunch.enable()
            } else {
                autolaunch.disable()
            };
            let autostart_on = autolaunch.is_enabled().unwrap_or(config.autostart);

            build_tray(app, autostart_on)?;

            // Show the widget on normal launches; stay quiet when started at login.
            let from_autostart = std::env::args().any(|a| a == "--autostart");
            if !from_autostart {
                spawn_action(&handle, Action::Widget);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == POPUP_LABEL {
                if let WindowEvent::Focused(false) = event {
                    if window.is_visible().unwrap_or(false) {
                        let _ = window.hide();
                    }
                    restore_hotkeys_after_recording(window.app_handle());
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running QuickTranslate");
}

// ---------------------------------------------------------------------------
// Tray & hotkey registration
// ---------------------------------------------------------------------------

fn build_tray(app: &tauri::App, autostart_on: bool) -> tauri::Result<()> {
    let translate_item = MenuItem::with_id(app, "translate", "翻译剪贴板 / 划词", true, None::<&str>)?;
    let widget_item = MenuItem::with_id(app, "widget", "打开翻译组件", true, None::<&str>)?;
    let settings_item = MenuItem::with_id(app, "settings", "设置…", true, None::<&str>)?;
    let autostart_item = CheckMenuItem::with_id(app, "autostart", "开机自启", true, autostart_on, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;

    app.state::<AppState>()
        .autostart_item
        .lock()
        .unwrap()
        .replace(autostart_item.clone());

    let menu = Menu::with_items(
        app,
        &[
            &translate_item,
            &widget_item,
            &sep1,
            &settings_item,
            &autostart_item,
            &sep2,
            &quit_item,
        ],
    )?;

    let mut builder = TrayIconBuilder::with_id("main")
        .tooltip("QuickTranslate")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "translate" => spawn_action(app, Action::Translate),
            "widget" => spawn_action(app, Action::Widget),
            "settings" => spawn_action(app, Action::Settings),
            "autostart" => toggle_autostart_from_tray(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                spawn_action(tray.app_handle(), Action::Widget);
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

fn toggle_autostart_from_tray(app: &AppHandle) {
    let state = app.state::<AppState>();
    let current = state.config.lock().unwrap().autostart;
    let target = !current;
    let result = if target {
        app.autolaunch().enable()
    } else {
        app.autolaunch().disable()
    };
    match result {
        Ok(()) => {
            {
                let mut cfg = state.config.lock().unwrap();
                cfg.autostart = target;
                if let Err(e) = cfg.save(&state.config_path) {
                    eprintln!("[config] save failed: {e}");
                }
            }
            if let Some(item) = state.autostart_item.lock().unwrap().as_ref() {
                let _ = item.set_checked(target);
            }
        }
        Err(e) => eprintln!("[autostart] toggle failed: {e}"),
    }
}

fn register_hotkeys(app: &AppHandle, hotkeys: &Hotkeys) -> Vec<String> {
    let mut errors = Vec::new();
    for (hk, label) in [(&hotkeys.translate, "翻译"), (&hotkeys.widget, "打开组件")] {
        match to_shortcut(hk) {
            Ok(shortcut) => {
                if let Err(e) = app.global_shortcut().register(shortcut) {
                    eprintln!("[hotkey] register {} failed: {e}", format_hotkey(hk));
                    errors.push(format!(
                        "快捷键 {} 注册失败，可能已被其他程序占用（{label}）",
                        format_hotkey(hk)
                    ));
                }
            }
            Err(e) => errors.push(format!("快捷键 {} 无效：{e}", format_hotkey(hk))),
        }
    }
    errors
}

fn unregister_hotkeys(app: &AppHandle, hotkeys: &Hotkeys) {
    for hk in [&hotkeys.translate, &hotkeys.widget] {
        if let Ok(shortcut) = to_shortcut(hk) {
            let _ = app.global_shortcut().unregister(shortcut);
        }
    }
}

/// If the popup was hidden (e.g. lost focus) while the settings page had hotkeys
/// unregistered for recording, put them back.
fn restore_hotkeys_after_recording(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.recording.swap(false, Ordering::SeqCst) {
        let cfg = state.config.lock().unwrap().clone();
        let errors = register_hotkeys(app, &cfg.hotkeys);
        *state.hotkey_errors.lock().unwrap() = errors;
    }
}

fn to_shortcut(hk: &Hotkey) -> Result<Shortcut, String> {
    if hk.modifiers.is_empty() {
        return Err("缺少修饰键".into());
    }
    let mut mods = Modifiers::empty();
    for m in &hk.modifiers {
        match m.as_str() {
            "Ctrl" | "Control" => mods |= Modifiers::CONTROL,
            "Alt" => mods |= Modifiers::ALT,
            "Shift" => mods |= Modifiers::SHIFT,
            "Meta" | "Super" => mods |= Modifiers::SUPER,
            other => return Err(format!("不支持的修饰键 {other}")),
        }
    }
    if !mods.intersects(Modifiers::CONTROL | Modifiers::ALT) {
        return Err("至少需要包含 Ctrl 或 Alt".into());
    }
    let code = Code::from_str(&hk.code).map_err(|_| format!("不支持的按键 {}", hk.code))?;
    Ok(Shortcut::new(Some(mods), code))
}

fn format_hotkey(hk: &Hotkey) -> String {
    let rank = |m: &str| match m {
        "Ctrl" | "Control" => 0,
        "Alt" => 1,
        "Shift" => 2,
        _ => 3,
    };
    let mut mods: Vec<&str> = hk
        .modifiers
        .iter()
        .map(|m| match m.as_str() {
            "Control" => "Ctrl",
            "Super" => "Win",
            other => other,
        })
        .collect();
    mods.sort_by_key(|m| rank(m));
    let mut parts: Vec<String> = mods.into_iter().map(|s| s.to_string()).collect();
    parts.push(key_display(&hk.code));
    parts.join("+")
}

fn key_display(code: &str) -> String {
    if let Some(rest) = code.strip_prefix("Key") {
        return rest.to_string();
    }
    if let Some(rest) = code.strip_prefix("Digit") {
        return rest.to_string();
    }
    if let Some(rest) = code.strip_prefix("Numpad") {
        return format!("Num{rest}");
    }
    match code {
        "Comma" => ",".into(),
        "Period" => ".".into(),
        "Slash" => "/".into(),
        "Semicolon" => ";".into(),
        "Quote" => "'".into(),
        "BracketLeft" => "[".into(),
        "BracketRight" => "]".into(),
        "Backslash" => "\\".into(),
        "Minus" => "-".into(),
        "Equal" => "=".into(),
        "Backquote" => "`".into(),
        other => other.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Trigger flow
// ---------------------------------------------------------------------------

fn spawn_action(app: &AppHandle, action: Action) {
    let app = app.clone();
    thread::spawn(move || trigger(&app, action));
}

fn trigger(app: &AppHandle, action: Action) {
    let state = app.state::<AppState>();
    let _guard = state.trigger_lock.lock().unwrap_or_else(|e| e.into_inner());
    restore_hotkeys_after_recording(app);

    match action {
        Action::Translate | Action::Widget => {
            let visible = app
                .get_webview_window(POPUP_LABEL)
                .map(|w| w.is_visible().unwrap_or(false))
                .unwrap_or(false);
            if visible {
                hide_and_restore(app);
                return;
            }
            remember_foreground(app);

            match action {
                Action::Translate => {
                    // Let the user release Alt before synthesizing Ctrl+C.
                    win::wait_modifiers_released(Duration::from_millis(900));
                    eprintln!("[trigger] translate, foreground='{}'", win::foreground_title());
                    let (selected, clipboard_text) = capture_selection(app);
                    let selected = selected.filter(|s| !s.trim().is_empty());
                    let text = match &selected {
                        Some(s) => s.clone(),
                        None => clipboard_text.unwrap_or_default(),
                    };
                    if text.trim().is_empty() {
                        show_popup(app, ShowPayload::new("widget", "", false, "empty"));
                    } else {
                        let origin = if selected.is_some() { "selection" } else { "clipboard" };
                        show_popup(app, ShowPayload::new("translate", &text, true, origin));
                    }
                }
                Action::Widget => {
                    // The widget is an empty input box with the caret ready: type or
                    // paste right away. Clipboard translation is Alt+T's job.
                    show_popup(app, ShowPayload::new("widget", "", false, "manual"));
                }
                _ => {}
            }
        }
        Action::Settings => {
            let visible = app
                .get_webview_window(POPUP_LABEL)
                .map(|w| w.is_visible().unwrap_or(false))
                .unwrap_or(false);
            if !visible {
                remember_foreground(app);
            }
            show_popup(app, ShowPayload::new("settings", "", false, "tray"));
        }
    }
}

fn remember_foreground(app: &AppHandle) {
    let state = app.state::<AppState>();
    let fg = win::foreground_window();
    let popup_hwnd = app
        .get_webview_window(POPUP_LABEL)
        .and_then(|w| w.hwnd().ok())
        .map(|h| h.0 as isize)
        .unwrap_or(0);
    if fg != 0 && fg != popup_hwnd {
        state.prev_fg.store(fg, Ordering::SeqCst);
    }
}

fn read_clipboard(app: &AppHandle) -> Option<String> {
    app.clipboard().read_text().ok()
}

/// Best-effort grab of the current selection: remember the clipboard, synthesize
/// Ctrl+C, wait for the clipboard sequence number to change and read the new text.
/// Returns (selected text, previous clipboard text). The previous clipboard text is
/// restored if something was copied.
fn capture_selection(app: &AppHandle) -> (Option<String>, Option<String>) {
    let clipboard = app.clipboard();
    let old = read_clipboard(app).filter(|s| !s.is_empty());
    let seq_before = unsafe { GetClipboardSequenceNumber() };
    eprintln!(
        "[capture] start seq={seq_before} old_len={}",
        old.as_ref().map(|s| s.chars().count()).unwrap_or(0)
    );

    win::send_ctrl_c();

    let mut selected: Option<String> = None;
    let deadline = Instant::now() + Duration::from_millis(450);
    loop {
        let seq_now = unsafe { GetClipboardSequenceNumber() };
        if seq_now != seq_before {
            // Give the source app a moment to finish writing, then read with retries.
            thread::sleep(Duration::from_millis(30));
            for attempt in 0..8 {
                match clipboard.read_text() {
                    Ok(text) => {
                        let text = text.trim_matches('\0').to_string();
                        eprintln!(
                            "[capture] seq {seq_before} -> {seq_now}, read attempt {attempt}, len={}",
                            text.chars().count()
                        );
                        if !text.trim().is_empty() {
                            selected = Some(text);
                        }
                        break;
                    }
                    Err(e) => {
                        eprintln!("[capture] read attempt {attempt} failed: {e}");
                        thread::sleep(Duration::from_millis(20));
                    }
                }
            }
            break;
        }
        if Instant::now() >= deadline {
            eprintln!("[capture] timeout, clipboard unchanged (seq={seq_before})");
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }

    if selected.is_some() {
        if let Some(old_text) = &old {
            let _ = clipboard.write_text(old_text);
        }
    }
    (selected, old)
}

fn show_popup(app: &AppHandle, payload: ShowPayload) {
    let state = app.state::<AppState>();
    let seq = state.popup_seq.fetch_add(1, Ordering::SeqCst) + 1;
    let payload = ShowPayload { seq, ..payload };

    // Wait until the frontend has booted (cold start right after login / launch).
    for _ in 0..500 {
        if state.ready.load(Ordering::SeqCst) {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }

    let Some(win) = app.get_webview_window(POPUP_LABEL) else {
        return;
    };
    if let Err(e) = win.emit(SHOW_EVENT, payload) {
        eprintln!("[popup] emit failed: {e}");
    }

    // Wait for the frontend to render, resize the window for the new content and
    // acknowledge with our seq, so the popup appears at the right size & position.
    {
        let mut done = state.layout_done.lock().unwrap_or_else(|e| e.into_inner());
        while *done < seq {
            let (guard, timeout) = state
                .layout_cv
                .wait_timeout(done, Duration::from_millis(800))
                .unwrap_or_else(|e| e.into_inner());
            done = guard;
            if timeout.timed_out() {
                break;
            }
        }
    }

    position_popup(&win);
    let _ = win.show();
    let _ = win.set_focus();
}

fn position_popup(win: &WebviewWindow) {
    let Ok(cursor) = win.cursor_position() else {
        return;
    };
    let size = win
        .outer_size()
        .unwrap_or_else(|_| PhysicalSize::new(POPUP_WIDTH as u32, 260));
    let monitors = win.available_monitors().unwrap_or_default();

    let mut bounds: Option<(i32, i32, i32, i32)> = None;
    for m in &monitors {
        let p = m.position();
        let s = m.size();
        let (mx, my, mw, mh) = (p.x, p.y, s.width as i32, s.height as i32);
        if cursor.x >= mx as f64
            && cursor.y >= my as f64
            && cursor.x < (mx + mw) as f64
            && cursor.y < (my + mh) as f64
        {
            bounds = Some((mx, my, mw, mh));
            break;
        }
    }
    if bounds.is_none() {
        if let Some(m) = monitors.first() {
            let p = m.position();
            let s = m.size();
            bounds = Some((p.x, p.y, s.width as i32, s.height as i32));
        }
    }
    let (mx, my, mw, mh) = bounds.unwrap_or((0, 0, 1920, 1080));

    let w = size.width as i32;
    let h = size.height as i32;
    let gap = 10;
    let mut x = cursor.x as i32 + gap;
    let mut y = cursor.y as i32 + gap;
    // Flip to the other side of the cursor when running out of room.
    if x + w > mx + mw - 4 {
        x = cursor.x as i32 - w - gap;
    }
    if y + h > my + mh - 4 {
        y = cursor.y as i32 - h - gap;
    }
    let min_x = mx + 4;
    let max_x = (mx + mw - w - 4).max(min_x);
    let min_y = my + 4;
    let max_y = (my + mh - h - 4).max(min_y);
    x = x.clamp(min_x, max_x);
    y = y.clamp(min_y, max_y);

    let _ = win.set_position(PhysicalPosition::new(x, y));
}

fn hide_and_restore(app: &AppHandle) {
    restore_hotkeys_after_recording(app);
    if let Some(win) = app.get_webview_window(POPUP_LABEL) {
        let _ = win.hide();
    }
    let prev = app.state::<AppState>().prev_fg.swap(0, Ordering::SeqCst);
    if prev != 0 {
        win::focus_window(prev);
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

fn config_view(state: &AppState) -> ConfigView {
    ConfigView {
        config: state.config.lock().unwrap().clone(),
        hotkey_errors: state.hotkey_errors.lock().unwrap().clone(),
    }
}

#[tauri::command]
fn frontend_ready(state: State<'_, AppState>) -> ConfigView {
    state.ready.store(true, Ordering::SeqCst);
    config_view(&state)
}

#[tauri::command]
fn get_config(state: State<'_, AppState>) -> ConfigView {
    config_view(&state)
}

#[tauri::command]
fn hide_popup(app: AppHandle) {
    hide_and_restore(&app);
}

#[tauri::command]
fn start_drag(window: WebviewWindow) -> Result<(), String> {
    window.start_dragging().map_err(|e| e.to_string())
}

#[tauri::command]
fn resize_popup(
    window: WebviewWindow,
    height: f64,
    seq: Option<u64>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let h = height.clamp(POPUP_MIN_H, POPUP_MAX_H);
    window
        .set_size(LogicalSize::new(POPUP_WIDTH, h))
        .map_err(|e| e.to_string())?;
    if let Some(seq) = seq {
        let mut done = state.layout_done.lock().unwrap_or_else(|e| e.into_inner());
        if seq > *done {
            *done = seq;
            state.layout_cv.notify_all();
        }
    }
    Ok(())
}

#[tauri::command]
fn copy_text(app: AppHandle, text: String) -> Result<(), String> {
    app.clipboard().write_text(text).map_err(|e| e.to_string())
}

#[tauri::command]
async fn translate_text(
    state: State<'_, AppState>,
    text: String,
    target: Option<String>,
    record: Option<bool>,
) -> Result<translate::TranslationResult, String> {
    let configured = state.config.lock().unwrap().target_lang.clone();
    let result = translate::translate(&state.client, &text, &configured, target.as_deref()).await?;
    // Live previews while typing pass record=false; only committed translations
    // (Enter, Alt+T, swap, retry, copy) end up in the history.
    if record.unwrap_or(true) {
        record_history(&state, &text, &result);
    }
    Ok(result)
}

fn push_history(
    state: &AppState,
    source_text: String,
    translated_text: String,
    detected_lang: String,
    target_lang: String,
    engine: String,
) {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let seq = state.history_seq.fetch_add(1, Ordering::SeqCst);
    let entry = HistoryEntry {
        id: format!("{millis}-{seq}"),
        source_text,
        translated_text,
        detected_lang,
        target_lang,
        engine,
        created_at: millis,
    };
    let mut history = state.history.lock().unwrap();
    history::add(&mut history, entry);
    if let Err(e) = history::save(&state.history_path, &history) {
        eprintln!("[history] save failed: {e}");
    }
}

fn record_history(state: &AppState, raw_input: &str, result: &translate::TranslationResult) {
    let source_text: String = raw_input
        .trim()
        .chars()
        .take(translate::MAX_INPUT_CHARS)
        .collect();
    if source_text.is_empty() || result.text.is_empty() {
        return;
    }
    push_history(
        state,
        source_text,
        result.text.clone(),
        result.detected_lang.clone(),
        result.target_lang.clone(),
        result.engine.clone(),
    );
}

/// Save a translation that was already displayed (e.g. a live preview the user
/// accepted by copying it) without translating the text a second time.
#[tauri::command]
fn save_history_entry(
    state: State<'_, AppState>,
    text: String,
    translated: String,
    detected: String,
    target: String,
    engine: String,
) -> Result<(), String> {
    let source_text: String = text.trim().chars().take(translate::MAX_INPUT_CHARS).collect();
    if source_text.is_empty() || translated.is_empty() {
        return Ok(());
    }
    push_history(&state, source_text, translated, detected, target, engine);
    Ok(())
}

#[tauri::command]
fn get_history(state: State<'_, AppState>) -> Vec<HistoryEntry> {
    state.history.lock().unwrap().clone()
}

#[tauri::command]
fn delete_history(state: State<'_, AppState>, id: String) -> Vec<HistoryEntry> {
    let mut history = state.history.lock().unwrap();
    history.retain(|e| e.id != id);
    if let Err(e) = history::save(&state.history_path, &history) {
        eprintln!("[history] save failed: {e}");
    }
    history.clone()
}

#[tauri::command]
fn clear_history(state: State<'_, AppState>) {
    let mut history = state.history.lock().unwrap();
    history.clear();
    if let Err(e) = history::save(&state.history_path, &history) {
        eprintln!("[history] save failed: {e}");
    }
}

#[tauri::command]
fn set_recording(app: AppHandle, state: State<'_, AppState>, active: bool) {
    if active {
        if !state.recording.swap(true, Ordering::SeqCst) {
            let cfg = state.config.lock().unwrap().clone();
            unregister_hotkeys(&app, &cfg.hotkeys);
        }
    } else {
        restore_hotkeys_after_recording(&app);
    }
}

#[tauri::command]
fn save_config(app: AppHandle, state: State<'_, AppState>, input: Config) -> Result<ConfigView, String> {
    // Validate first.
    let new_translate = to_shortcut(&input.hotkeys.translate).map_err(|e| format!("翻译快捷键：{e}"))?;
    let new_widget = to_shortcut(&input.hotkeys.widget).map_err(|e| format!("组件快捷键：{e}"))?;
    if input.hotkeys.translate == input.hotkeys.widget {
        return Err("两个快捷键不能相同".into());
    }
    if !translate::SUPPORTED_TARGETS.contains(&input.target_lang.as_str()) {
        return Err("不支持的目标语言".into());
    }

    let old = state.config.lock().unwrap().clone();
    let old_translate = to_shortcut(&old.hotkeys.translate)?;
    let old_widget = to_shortcut(&old.hotkeys.widget)?;

    // Ensure no hotkeys are unregistered for recording at this point.
    restore_hotkeys_after_recording(&app);

    // Apply autostart first.
    let autolaunch = app.autolaunch();
    if input.autostart != old.autostart {
        let result = if input.autostart {
            autolaunch.enable()
        } else {
            autolaunch.disable()
        };
        result.map_err(|e| format!("设置开机自启失败：{e}"))?;
    }

    // Re-register both hotkeys with rollback on failure.
    let gs = app.global_shortcut();
    let _ = gs.unregister(old_translate.clone());
    let _ = gs.unregister(old_widget.clone());

    let mut failure: Option<String> = None;
    if gs.register(new_translate.clone()).is_err() {
        failure = Some(format!(
            "快捷键 {} 注册失败，可能已被其他程序占用",
            format_hotkey(&input.hotkeys.translate)
        ));
    } else if gs.register(new_widget.clone()).is_err() {
        let _ = gs.unregister(new_translate.clone());
        failure = Some(format!(
            "快捷键 {} 注册失败，可能已被其他程序占用",
            format_hotkey(&input.hotkeys.widget)
        ));
    }

    if let Some(message) = failure {
        let _ = gs.register(old_translate.clone());
        let _ = gs.register(old_widget.clone());
        if input.autostart != old.autostart {
            let _ = if old.autostart {
                autolaunch.enable()
            } else {
                autolaunch.disable()
            };
        }
        return Err(message);
    }

    if let Err(e) = input.save(&state.config_path) {
        // Keep the running state consistent with what actually got registered.
        let _ = gs.unregister(new_translate.clone());
        let _ = gs.unregister(new_widget.clone());
        let _ = gs.register(old_translate.clone());
        let _ = gs.register(old_widget.clone());
        if input.autostart != old.autostart {
            let _ = if old.autostart {
                autolaunch.enable()
            } else {
                autolaunch.disable()
            };
        }
        return Err(e);
    }

    *state.config.lock().unwrap() = input.clone();
    state.hotkey_errors.lock().unwrap().clear();
    if let Some(item) = state.autostart_item.lock().unwrap().as_ref() {
        let _ = item.set_checked(input.autostart);
    }

    Ok(config_view(&state))
}
