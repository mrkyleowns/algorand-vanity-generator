//! What the interface sees. `src/lib/types.ts` mirrors these types. None of them holds a secret.

use std::{path::PathBuf, time::{SystemTime, UNIX_EPOCH}};

use algorand_vanity::{gpu, search::Ending, Account, MAX_THREADS};
use serde::{Deserialize, Serialize};

/// Most addresses one search can be asked for
pub const MAX_COUNT: usize = 1000;
/// Most wallets kept in memory. Only a search without an end can get there.
pub const MAX_WALLETS: usize = 10_000;

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

pub fn cpu_threads() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get()).min(MAX_THREADS)
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DeviceKind {
    Cpu,
    Gpu,
}

/// What kind of text to look for
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// A prefix, a suffix, or both in one address
    Ends,
    /// Any of several patterns
    Patterns,
    /// Any phrase of common words
    Words,
}

/// Where patterns may be
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Place {
    Start,
    End,
    /// At the start or at the end
    Either,
    Anywhere,
}

/// When a search ends by itself
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum StopWhen {
    /// `count` addresses were found
    Count,
    /// Each pattern was found once
    EachOnce,
    /// Not until the user stops it
    Never,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum WordSource {
    BuiltIn,
    Bip39,
    File,
}

/// How phrases are made in `Mode::Words`. The same options as in the command-line program.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct WordOptions {
    pub source: WordSource,
    pub file: Option<PathBuf>,
    pub phrase_len: usize,
    pub max_parts: usize,
    pub min_word_len: usize,
    pub max_words: usize,
    /// Also use filler words and the blocked ones
    pub keep_all: bool,
    pub max_phrases: u64,
}

impl Default for WordOptions {
    fn default() -> Self {
        WordOptions {
            source: WordSource::BuiltIn,
            file: None,
            phrase_len: 12,
            max_parts: 2,
            min_word_len: 3,
            max_words: 5000,
            keep_all: false,
            max_phrases: 100_000_000,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SearchConfig {
    /// The kind of account to make
    pub account: Account,
    pub mode: Mode,
    pub prefix: String,
    pub suffix: String,
    /// As typed: separated by spaces, commas or new lines
    pub patterns: String,
    pub place: Place,
    /// Digits that look like a letter count as that letter
    pub lookalikes: bool,
    pub words: WordOptions,
    pub stop: StopWhen,
    /// Number of addresses to find
    pub count: usize,
    pub threads: usize,
    pub device: DeviceKind,
}

impl Default for SearchConfig {
    fn default() -> Self {
        SearchConfig {
            account: Account::default(),
            mode: Mode::Ends,
            prefix: String::new(),
            suffix: String::new(),
            patterns: String::new(),
            place: Place::Start,
            lookalikes: false,
            words: WordOptions::default(),
            stop: StopWhen::Count,
            count: 1,
            threads: cpu_threads(),
            device: DeviceKind::Cpu,
        }
    }
}

impl SearchConfig {
    /// Bring the values into range. They may come from a file or from another computer.
    pub fn clamped(mut self) -> Self {
        self.count = self.count.clamp(1, MAX_COUNT);
        self.threads = self.threads.clamp(1, cpu_threads());
        if self.mode == Mode::Words {
            self.device = DeviceKind::Gpu; // only the GPU is fast enough
        }
        if self.mode != Mode::Patterns && self.stop == StopWhen::EachOnce {
            self.stop = StopWhen::Count;
        }
        self
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Idle,
    /// The driver is loading the GPU code, which takes longer the first time
    Preparing,
    Running,
    Stopping,
    Complete,
    Stopped,
    Failed,
    /// Only in the history: the app ended while this search was running
    Interrupted,
}

impl Phase {
    pub fn is_active(self) -> bool {
        matches!(self, Phase::Preparing | Phase::Running | Phase::Stopping)
    }
}

impl From<&Ending> for Phase {
    fn from(ending: &Ending) -> Self {
        match ending {
            Ending::Complete => Phase::Complete,
            Ending::Stopped => Phase::Stopped,
            Ending::Failed(_) => Phase::Failed,
        }
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub phase: Phase,
    /// What went wrong, or a warning
    pub message: Option<String>,
    pub config: SearchConfig,
    pub attempts: u64,
    /// Addresses per second, smoothed
    pub rate: f64,
    pub average_rate: f64,
    pub elapsed_ms: u64,
    /// Wallets found
    pub found: usize,
    /// How far the search is towards its end: wallets, or patterns with `StopWhen::EachOnce`
    pub done: usize,
    /// None if it only ends when the user stops it
    pub goal: Option<usize>,
    /// Chance that one address matches something that is still wanted
    pub chance: f64,
    /// The first few patterns still being searched for
    pub bars: Vec<Bar>,
    /// Patterns that are not in `bars`
    pub more: usize,
    /// The last wallet that was found
    pub newest: Option<u64>,
}

/// One pattern, or the whole search if it has only one target
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Bar {
    pub name: String,
    /// Chance that one address matches
    pub chance: f64,
    /// Chance that a match would have turned up since the last one
    pub chance_by_now: f64,
}

impl Progress {
    pub fn new(phase: Phase, config: SearchConfig, goal: Option<usize>, chance: f64) -> Self {
        Progress {
            phase,
            message: None,
            config,
            attempts: 0,
            rate: 0.0,
            average_rate: 0.0,
            elapsed_ms: 0,
            found: 0,
            done: 0,
            goal,
            chance,
            bars: Vec::new(),
            more: 0,
            newest: None,
        }
    }
}

/// The public side of a wallet
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WalletView {
    pub id: u64,
    pub account: Account,
    pub address: String,
    /// What matches, such as "ALGO..." or "LETTERS RAP"
    pub label: String,
    /// The matching characters of the address, as start and end
    pub spans: Vec<(usize, usize)>,
    pub found_at: u64,
    /// The recovery phrase has been saved to a file
    pub exported: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: u64,
    pub config: SearchConfig,
    pub started_at: u64,
    pub elapsed_ms: u64,
    pub attempts: u64,
    pub found: usize,
    pub phase: Phase,
}

/// How searches are spread over the GPU
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct GpuSettings {
    pub iters: u32,
    pub batch: u32,
    pub window: u32,
}

impl Default for GpuSettings {
    fn default() -> Self {
        gpu::GpuSettings::default().into()
    }
}

impl From<gpu::GpuSettings> for GpuSettings {
    fn from(gpu::GpuSettings { iters, batch, window }: gpu::GpuSettings) -> Self {
        GpuSettings { iters, batch, window }
    }
}

impl From<GpuSettings> for gpu::GpuSettings {
    fn from(GpuSettings { iters, batch, window }: GpuSettings) -> Self {
        gpu::GpuSettings { iters, batch, window }
    }
}

impl GpuSettings {
    pub fn clamped(self) -> Self {
        GpuSettings { iters: self.iters.clamp(1, 1024), batch: self.batch.clamp(1, 64), window: self.window.clamp(2, 16) }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    Dark,
    Light,
    System,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub theme: Theme,
    /// What the search form starts with
    pub defaults: SearchConfig,
    /// Search on the GPU if there is one that can be used. Off once the user has chosen a default.
    pub auto_device: bool,
    pub gpu: GpuSettings,
    /// None: the Documents folder
    pub export_dir: Option<PathBuf>,
    pub notify_match: bool,
    pub notify_finish: bool,
    pub confirm_close: bool,
    pub keep_awake: bool,
    pub save_history: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: Theme::Dark,
            defaults: SearchConfig::default(),
            auto_device: true,
            gpu: GpuSettings::default(),
            export_dir: None,
            notify_match: true,
            notify_finish: true,
            confirm_close: true,
            keep_awake: true,
            save_history: true,
        }
    }
}
