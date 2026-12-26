//! What the interface can ask for. Anything that shows or saves a recovery phrase, or could lose
//! one, is confirmed in a Windows dialog opened from here, so the web page can't skip that step.

use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use algorand_vanity::{
    gpu::{self, GpuInfo},
    Account,
};
use serde::Serialize;
use tauri::{AppHandle, Manager, State, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use crate::{
    apply_theme,
    bench::{GpuTest, TestKind, TestLoad},
    export,
    model::{cpu_threads, HistoryEntry, Progress, SearchConfig, Settings, WalletView, MAX_COUNT},
    query::{self, Outlook},
    state::{lock, AppState},
};

type AppStateRef<'a> = State<'a, Arc<AppState>>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    progress: Progress,
    wallets: Vec<WalletView>,
    settings: Settings,
    history: Vec<HistoryEntry>,
    version: String,
    cpu_threads: usize,
    max_count: usize,
    gpu_test: Option<GpuTest>,
}

/// Everything the page needs when it (re)loads
#[tauri::command]
pub fn snapshot(app: AppHandle, state: AppStateRef) -> Snapshot {
    Snapshot {
        progress: state.controller.progress(),
        wallets: lock(&state.vault).views(),
        settings: state.settings(),
        history: state.history(),
        version: app.package_info().version.to_string(),
        cpu_threads: cpu_threads(),
        max_count: MAX_COUNT,
        gpu_test: state.bench.latest(),
    }
}

/// The GPU that searches can use, or why there is none
#[tauri::command(async)]
pub fn gpu_info() -> Result<GpuInfo, String> {
    std::panic::catch_unwind(gpu::detect).unwrap_or_else(|_| Err("CUDA could not be loaded.".into()))
}

/// Is this search possible, and what can be expected from it?
#[tauri::command(async)]
pub fn check_search(state: AppStateRef, config: SearchConfig) -> Outlook {
    query::outlook(&config.clamped(), state.settings().gpu)
}

#[tauri::command(async)]
pub fn start_search(app: AppHandle, state: AppStateRef, config: SearchConfig) -> Result<Progress, String> {
    state.controller.start(&app, &state, config)
}

#[tauri::command]
pub fn stop_search(app: AppHandle, state: AppStateRef) {
    state.controller.stop(&app);
}

#[tauri::command]
pub fn start_gpu_test(app: AppHandle, state: AppStateRef, kind: TestKind, load: TestLoad) -> Result<GpuTest, String> {
    state.bench.start(&app, &state, kind, load)
}

#[tauri::command]
pub fn stop_gpu_test(state: AppStateRef) {
    state.bench.stop();
}

/// Ask in a Windows dialog. Must not run on the main thread, which has to draw it.
pub fn confirm(window: &WebviewWindow, title: &str, text: &str, yes: &str) -> bool {
    window
        .dialog()
        .message(text)
        .title(title)
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(yes.into(), "Cancel".into()))
        .parent(window)
        .blocking_show()
}

static DIALOG_OPEN: AtomicBool = AtomicBool::new(false);

/// Held while a command is asking the user something. A double-click must not ask twice.
struct OneDialog;

impl OneDialog {
    fn open() -> Option<Self> {
        (!DIALOG_OPEN.swap(true, Ordering::Relaxed)).then_some(OneDialog)
    }
}

impl Drop for OneDialog {
    fn drop(&mut self) {
        DIALOG_OPEN.store(false, Ordering::Relaxed);
    }
}

/// The same words are valid for an ordinary account, which looks like losing the wallet
const FALCON_IMPORT: &str = "only as that kind of account. As an ordinary account, the same words open a different, empty address.";

/// The words of a recovery phrase, if the user agrees to show them. While they are on screen,
/// the window is left out of screenshots and screen sharing.
#[tauri::command(async)]
pub fn reveal_phrase(window: WebviewWindow, state: AppStateRef, id: u64) -> Result<Option<Vec<String>>, String> {
    let Some(_one) = OneDialog::open() else { return Ok(None) };
    let gone = || "This wallet is no longer in the list.".to_string();
    let (address, account) =
        lock(&state.vault).phrase(id).map(|(view, _)| (view.address.clone(), view.account)).ok_or_else(gone)?;
    let falcon = match account {
        Account::Ed25519 => String::new(),
        Account::Falcon => format!("This is a Falcon-1024 account. Import it {FALCON_IMPORT}\n\n"),
    };
    let text = format!(
        "This shows the 25-word recovery phrase of\n{address}\n\n{falcon}\
         Anyone who sees these words can take everything in the wallet. Make sure nobody is looking at your screen."
    );
    if !confirm(&window, "Show recovery phrase?", &text, "Show phrase") {
        return Ok(None);
    }
    window.set_content_protected(true).map_err(|e| format!("The window could not be protected: {e}"))?;
    let vault = lock(&state.vault);
    let (_, phrase) = vault.phrase(id).ok_or_else(gone)?;
    Ok(Some(phrase.expose().split(' ').map(String::from).collect()))
}

#[tauri::command]
pub fn hide_phrase(window: WebviewWindow) {
    let _ = window.set_content_protected(false);
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Exported {
    path: PathBuf,
    count: usize,
    /// The wallets were added to a file that already had some
    added: bool,
}

/// Save the chosen wallets, or all of them. Returns nothing if the user cancels.
#[tauri::command(async)]
pub fn export_wallets(
    app: AppHandle,
    window: WebviewWindow,
    state: AppStateRef,
    ids: Option<Vec<u64>>,
    with_phrases: bool,
) -> Result<Option<Exported>, String> {
    let Some(_one) = OneDialog::open() else { return Ok(None) };
    let wallets = lock(&state.vault).select(ids.as_deref());
    let count = wallets.len();
    if count == 0 {
        return Err("There are no wallets to export.".into());
    }
    if with_phrases {
        let what = if count == 1 { "the recovery phrase of 1 wallet".into() } else { format!("the recovery phrases of {count} wallets") };
        let falcon = if lock(&state.vault).has_falcon(ids.as_deref()) {
            format!("\n\nFalcon-1024 accounts are marked in the file. Import them {FALCON_IMPORT}")
        } else {
            String::new()
        };
        let text = format!(
            "This saves {what} to a file that is not encrypted.\n\n\
             Anyone who can open the file can take everything in the wallets. Keep it somewhere safe and never send it to anyone.{falcon}"
        );
        if !confirm(&window, "Export recovery phrases?", &text, "Choose file") {
            return Ok(None);
        }
    }

    let mut dialog = window.dialog().file().set_parent(&window);
    if let Some(folder) = state.settings().export_dir.filter(|d| d.is_dir()).or_else(|| app.path().document_dir().ok()) {
        dialog = dialog.set_directory(folder);
    }
    dialog = if with_phrases {
        dialog
            .set_title("Export wallets with recovery phrases")
            .set_file_name("algorand-wallets-PRIVATE.json")
            .add_filter("Wallets with recovery phrases", &["json"])
    } else {
        dialog
            .set_title("Export public addresses")
            .set_file_name("algorand-addresses.csv")
            .add_filter("CSV table", &["csv"])
            .add_filter("JSON", &["json"])
    };
    let Some(file) = dialog.blocking_save_file() else { return Ok(None) };
    let path = file.into_path().map_err(|e| format!("That location can't be used: {e}"))?;

    let mut added = false;
    if with_phrases {
        if let Some(service) = export::cloud_folder(&path) {
            let text = format!(
                "This folder is synced to {service}, so the recovery phrases would be uploaded to the internet.\n\n\
                 It is safer to choose a folder that stays on this computer."
            );
            if !confirm(&window, "Save to a synced folder?", &text, "Save anyway") {
                return Ok(None);
            }
        }
        let ids: Vec<u64> = wallets.iter().map(|w| w.id).collect();
        let records = lock(&state.vault).records(&ids);
        if records.len() != count {
            return Err("Some of these wallets were removed. Nothing was saved.".into());
        }
        added = export::write_secret(&path, &records)?;
        lock(&state.vault).mark_exported(&ids);
    } else {
        export::write_public(&path, &wallets)?;
    }
    Ok(Some(Exported { path, count, added }))
}

/// Forget the chosen wallets, or all of them. Returns whether that was done.
#[tauri::command(async)]
pub fn remove_wallets(window: WebviewWindow, state: AppStateRef, ids: Option<Vec<u64>>) -> bool {
    let Some(_one) = OneDialog::open() else { return false };
    let unsaved = lock(&state.vault).unsaved(ids.as_deref());
    if unsaved > 0 {
        let text = format!("{}\n\nThis can't be undone.", unsaved_warning(unsaved, "Removing"));
        if !confirm(&window, "Remove without exporting?", &text, "Remove") {
            return false;
        }
    }
    lock(&state.vault).remove(ids.as_deref());
    true
}

pub fn unsaved_warning(n: usize, action: &str) -> String {
    match n {
        1 => format!("The recovery phrase of 1 wallet has not been exported. {action} it now means losing that wallet for good."),
        n => format!("The recovery phrases of {n} wallets have not been exported. {action} them now means losing those wallets for good."),
    }
}

#[tauri::command]
pub fn history(state: AppStateRef) -> Vec<HistoryEntry> {
    state.history()
}

/// Delete one entry, or all of them, except for the search that is running
#[tauri::command]
pub fn delete_history(state: AppStateRef, id: Option<u64>) -> Result<Vec<HistoryEntry>, String> {
    state.change_history(|h| h.retain(|e| e.phase.is_active() || id.is_some_and(|id| id != e.id)))?;
    Ok(state.history())
}

#[tauri::command]
pub fn save_settings(window: WebviewWindow, state: AppStateRef, settings: Settings) -> Result<Settings, String> {
    let saved = state.set_settings(settings)?;
    apply_theme(&window, saved.theme);
    Ok(saved)
}

/// Patterns from a file that the user picks, one per line. Returns nothing if they cancel.
#[tauri::command(async)]
pub fn load_patterns(window: WebviewWindow) -> Result<Option<String>, String> {
    let Some(_one) = OneDialog::open() else { return Ok(None) };
    let dialog = window.dialog().file().set_parent(&window).set_title("Load patterns");
    let file = dialog.add_filter("Lists of patterns", &["json", "txt"]).blocking_pick_file();
    let Some(path) = file.and_then(|f| f.into_path().ok()) else { return Ok(None) };
    query::read_patterns(&path).map(|list| Some(list.join("\n")))
}

/// Let the user pick a word list. Returns nothing if they cancel.
#[tauri::command(async)]
pub fn pick_word_file(window: WebviewWindow) -> Option<PathBuf> {
    let _one = OneDialog::open()?;
    let dialog = window.dialog().file().set_parent(&window).set_title("Word list, with one word per line");
    dialog.add_filter("Text files", &["txt"]).add_filter("All files", &["*"]).blocking_pick_file()?.into_path().ok()
}

/// Let the user pick a folder. Returns nothing if they cancel.
#[tauri::command(async)]
pub fn pick_folder(window: WebviewWindow) -> Option<PathBuf> {
    let _one = OneDialog::open()?;
    let dialog = window.dialog().file().set_parent(&window).set_title("Default export folder");
    dialog.blocking_pick_folder().and_then(|f| f.into_path().ok())
}
