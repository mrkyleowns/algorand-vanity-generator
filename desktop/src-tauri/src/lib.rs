//! The desktop app: a window around the search engine in the `algorand-vanity` library.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};

use tauri::{webview::PageLoadEvent, AppHandle, Manager, WebviewWindow, WindowEvent};

use model::Theme;
use state::{lock, AppState};

mod bench;
mod commands;
mod controller;
mod export;
mod model;
mod query;
mod state;
mod store;
mod system;
mod vault;

/// Match the title bar to the page
fn apply_theme(window: &WebviewWindow, theme: Theme) {
    let _ = window.set_theme(match theme {
        Theme::Dark => Some(tauri::Theme::Dark),
        Theme::Light => Some(tauri::Theme::Light),
        Theme::System => None,
    });
    color_title_bar(window);
}

fn color_title_bar(window: &WebviewWindow) {
    let light = window.theme().is_ok_and(|t| t == tauri::Theme::Light);
    system::color_title_bar(window, if light { [0xec, 0xef, 0xf3] } else { [0x0b, 0x0e, 0x13] });
}

/// May the window close now? If a search is running or wallets would be lost, ask first, on
/// another thread, and close afterwards if the user agrees.
fn may_close(app: &AppHandle) -> bool {
    static ASKING: AtomicBool = AtomicBool::new(false);

    let state = Arc::clone(&app.state::<Arc<AppState>>());
    let running = state.controller.is_active();
    let unsaved = lock(&state.vault).unsaved(None);
    if !running && unsaved == 0 && !state.bench.is_running() {
        return true;
    }
    if ASKING.swap(true, Ordering::Relaxed) {
        return false;
    }
    let app = app.clone();
    thread::spawn(move || {
        let ask = unsaved > 0 || (running && state.settings().confirm_close);
        let mut text = Vec::new();
        if running {
            text.push("A search is still running. Closing the app stops it.".to_string());
        }
        if unsaved > 0 {
            text.push(commands::unsaved_warning(unsaved, "Closing the app without saving"));
        }
        let agreed = !ask
            || app.get_webview_window("main").is_none_or(|w| {
                commands::confirm(&w, "Close Algorand Vanity Generator?", &text.join("\n\n"), "Close app")
            });
        if agreed {
            shut_down(&app, &state);
        }
        ASKING.store(false, Ordering::Relaxed);
    });
    false
}

fn shut_down(app: &AppHandle, state: &AppState) {
    state.controller.stop(app);
    state.bench.stop();
    // Preparing the GPU can't be interrupted, but nothing is lost by ending the process then
    state.controller.wait(Duration::from_secs(3));
    state.bench.wait(Duration::from_secs(3));
    lock(&state.vault).remove(None);
    app.exit(0);
}

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            let state = AppState::load(app.path().app_data_dir()?);
            let theme = state.settings().theme;
            app.manage(Arc::new(state));
            if let Some(window) = app.get_webview_window("main") {
                apply_theme(&window, theme);
            }
            Ok(())
        })
        // The window starts hidden, so that it never shows up empty
        .on_page_load(|webview, payload| {
            if payload.event() == PageLoadEvent::Finished {
                let _ = webview.window().show();
            }
        })
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } => {
                if !may_close(window.app_handle()) {
                    api.prevent_close();
                }
            }
            WindowEvent::ThemeChanged(_) => {
                if let Some(window) = window.app_handle().get_webview_window(window.label()) {
                    color_title_bar(&window);
                }
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            commands::snapshot,
            commands::gpu_info,
            commands::check_search,
            commands::start_search,
            commands::stop_search,
            commands::start_gpu_test,
            commands::stop_gpu_test,
            commands::load_patterns,
            commands::pick_word_file,
            commands::reveal_phrase,
            commands::hide_phrase,
            commands::export_wallets,
            commands::remove_wallets,
            commands::history,
            commands::delete_history,
            commands::save_settings,
            commands::pick_folder,
        ])
        .run(tauri::generate_context!());
    if let Err(e) = app {
        eprintln!("The app could not start: {e}");
        std::process::exit(1);
    }
}
