//! Everything the app remembers, shared by the commands and the search thread.

use std::{
    path::PathBuf,
    sync::{Mutex, MutexGuard, PoisonError},
};

use crate::{
    bench::Bench,
    controller::Controller,
    model::{HistoryEntry, Phase, Settings},
    store,
    vault::Vault,
};

const MAX_HISTORY: usize = 200;

/// Lock, even if another thread panicked while holding the lock: the data is still usable
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct AppState {
    pub vault: Mutex<Vault>,
    pub controller: Controller,
    pub bench: Bench,
    /// Held while a search or a GPU test starts, because only one of them can run at a time
    pub starting: Mutex<()>,
    settings: Mutex<Settings>,
    history: Mutex<Vec<HistoryEntry>>,
    folder: PathBuf,
}

impl AppState {
    pub fn load(folder: PathBuf) -> Self {
        let mut settings: Settings = store::load(&folder.join("settings.json"));
        settings.defaults = settings.defaults.clamped();
        settings.gpu = settings.gpu.clamped();
        let mut history: Vec<HistoryEntry> = store::load(&folder.join("history.json"));
        for entry in history.iter_mut().filter(|e| e.phase.is_active()) {
            entry.phase = Phase::Interrupted;
        }
        AppState {
            vault: Mutex::default(),
            controller: Controller::new(settings.defaults.clone()),
            bench: Bench::default(),
            starting: Mutex::default(),
            settings: Mutex::new(settings),
            history: Mutex::new(history),
            folder,
        }
    }

    pub fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }

    pub fn set_settings(&self, mut settings: Settings) -> Result<Settings, String> {
        settings.defaults = settings.defaults.clamped();
        settings.gpu = settings.gpu.clamped();
        let mut current = lock(&self.settings);
        store::save(&self.folder.join("settings.json"), &settings)?;
        *current = settings.clone();
        Ok(settings)
    }

    /// Searches, newest first
    pub fn history(&self) -> Vec<HistoryEntry> {
        lock(&self.history).clone()
    }

    pub fn change_history(&self, change: impl FnOnce(&mut Vec<HistoryEntry>)) -> Result<(), String> {
        let mut history = lock(&self.history);
        change(&mut history);
        history.truncate(MAX_HISTORY);
        store::save(&self.folder.join("history.json"), &*history)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{now_ms, DeviceKind, SearchConfig, Theme};

    #[test]
    fn remembers_settings_and_history_but_no_secrets() {
        let folder = std::env::temp_dir().join(format!("vanity-app-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);

        let state = AppState::load(folder.clone());
        assert_eq!(state.settings().theme, Theme::Dark);
        let mut settings = state.settings();
        settings.theme = Theme::Light;
        settings.auto_device = false;
        settings.defaults.threads = 100_000; // brought into range
        state.set_settings(settings).unwrap();
        lock(&state.vault).add(crate::vault::tests::found("ALGOXX"));
        let entry = |id, phase| HistoryEntry {
            id,
            config: SearchConfig { prefix: "ALGO".into(), ..Default::default() },
            started_at: now_ms(),
            elapsed_ms: 5,
            attempts: 10,
            found: 1,
            phase,
        };
        state.change_history(|h| h.extend([entry(2, Phase::Running), entry(1, Phase::Complete)])).unwrap();

        for file in std::fs::read_dir(&folder).unwrap() {
            let text = std::fs::read_to_string(file.unwrap().path()).unwrap();
            assert!(!text.contains("secret") && !text.contains("ALGOXX"));
        }

        // Started again after a crash
        let state = AppState::load(folder.clone());
        assert_eq!(state.settings().theme, Theme::Light);
        assert!(!state.settings().auto_device);
        assert_eq!(state.settings().defaults.threads, crate::model::cpu_threads());
        let phases: Vec<Phase> = state.history().iter().map(|e| e.phase).collect();
        assert_eq!(phases, [Phase::Interrupted, Phase::Complete]);

        // Files from version 1.0.0
        let old = r#"{"prefix":"ALGO","suffix":"","caseSensitive":true,"count":3,"threads":1,"device":"gpu"}"#;
        std::fs::write(folder.join("settings.json"), format!(r#"{{"theme":"light","defaults":{old}}}"#)).unwrap();
        let entry = format!(r#"[{{"id":1,"config":{old},"startedAt":1,"elapsedMs":2,"attempts":3,"found":3,"phase":"complete"}}]"#);
        std::fs::write(folder.join("history.json"), entry).unwrap();
        let state = AppState::load(folder.clone());
        assert_eq!(state.settings().theme, Theme::Light);
        assert_eq!(state.settings().gpu, Default::default());
        assert!(state.settings().auto_device);
        let config = SearchConfig { prefix: "ALGO".into(), count: 3, threads: 1, device: DeviceKind::Gpu, ..Default::default() };
        assert_eq!(state.history()[0].config, config);

        // A damaged file must not stop the app from starting
        std::fs::write(folder.join("settings.json"), "{\"theme\": ").unwrap();
        assert_eq!(AppState::load(folder.clone()).settings().theme, Theme::Dark);
        assert!(folder.join("settings.bad").exists());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
