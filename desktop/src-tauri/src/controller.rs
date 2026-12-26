//! Runs searches on their own thread and reports on them. The engine's threads never wait for
//! the interface: this thread reads their counter a few times a second.

use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

use algorand_vanity::{
    odds,
    search::{Device, Ending, Engine, Found, Query, Search, Until},
    Account,
};
use tauri::{AppHandle, Emitter};
use tauri_plugin_notification::NotificationExt;

use crate::{
    model::{
        now_ms, Bar, DeviceKind, GpuSettings, HistoryEntry, Mode, Phase, Progress, SearchConfig, StopWhen, WalletView,
        MAX_WALLETS,
    },
    query::{self, Plan},
    state::{lock, AppState},
    system::KeepAwake,
};

/// How often a running search is looked at, and how often the interface hears about it
const TICK: Duration = Duration::from_millis(50);
const REPORT: Duration = Duration::from_millis(250);
/// Least time between two updates of the list of wallets
const SHOW: Duration = Duration::from_millis(100);
/// Least time between two notifications about matches
const NOTIFY: Duration = Duration::from_secs(10);
/// Patterns shown with a progress bar; the others are only counted
const MAX_BARS: usize = 4;
const FULL: &str = "The list of wallets is full. Export the ones you want to keep, then clear the list.";

enum Signal {
    Stop,
    /// A wallet, and which of the query's targets it matches
    Found(WalletView, Vec<usize>),
}

/// Progress towards one of the query's targets
struct Track {
    name: String,
    chance: f64,
    /// Addresses checked when it was last found
    found_at: u64,
    wanted: bool,
}

pub struct Controller {
    progress: Mutex<Progress>,
    /// Reaches the thread of the current search
    signal: Mutex<Option<Sender<Signal>>>,
    /// Kept between searches, because preparing it takes seconds. One for each kind of account.
    gpus: Mutex<Vec<(GpuSettings, Engine)>>,
}

struct Report {
    ending: Ending,
    warning: Option<String>,
}

impl From<Ending> for Report {
    fn from(ending: Ending) -> Self {
        Report { ending, warning: None }
    }
}

impl Controller {
    pub fn new(config: SearchConfig) -> Self {
        Controller {
            progress: Mutex::new(Progress::new(Phase::Idle, config, None, 0.0)),
            signal: Mutex::default(),
            gpus: Mutex::default(),
        }
    }

    pub fn progress(&self) -> Progress {
        lock(&self.progress).clone()
    }

    pub fn is_active(&self) -> bool {
        lock(&self.progress).phase.is_active()
    }

    /// Change what the interface shows, and tell it
    fn update(&self, app: &AppHandle, change: impl FnOnce(&mut Progress)) {
        let mut progress = lock(&self.progress);
        change(&mut progress);
        let _ = app.emit("search-progress", &*progress);
    }

    pub fn stop(&self, app: &AppHandle) {
        if let Some(signal) = &*lock(&self.signal) {
            let _ = signal.send(Signal::Stop);
        }
        self.update(app, |p| {
            if p.phase.is_active() {
                p.phase = Phase::Stopping;
            }
        });
    }

    /// Wait for the current search to end. Returns false if it takes too long.
    pub fn wait(&self, limit: Duration) -> bool {
        let start = Instant::now();
        while self.is_active() {
            if start.elapsed() > limit {
                return false;
            }
            thread::sleep(Duration::from_millis(10));
        }
        true
    }

    pub fn start(&self, app: &AppHandle, state: &Arc<AppState>, config: SearchConfig) -> Result<Progress, String> {
        let mut config = config.clamped();
        let plan = query::plan(&config, state.settings().gpu)
            .map_err(|e| e.into_values().next().unwrap_or_else(|| "This search can't be used.".into()))?;
        // The history shows the text as it is searched for
        config.prefix = config.prefix.trim().to_ascii_uppercase();
        config.suffix = config.suffix.trim().to_ascii_uppercase();
        let mut chance = 0.0;
        let mut targets = 1;
        if let Plan::Ready(query) = &plan {
            let all = query.targets();
            (chance, targets) = (odds::chance_of_any(all.iter().map(|t| t.1)), all.len());
            if config.mode == Mode::Patterns {
                config.patterns = all.into_iter().map(|t| t.0).collect::<Vec<_>>().join(" ");
            }
        }
        let goal = match config.stop {
            StopWhen::Count => Some(config.count),
            StopWhen::EachOnce => Some(targets),
            StopWhen::Never => None,
        };

        let _starting = lock(&state.starting);
        if state.bench.is_running() {
            return Err("The GPU is being tested. Wait for that to end, or stop it on the GPU page.".into());
        }
        if lock(&state.vault).len() >= MAX_WALLETS {
            return Err(FULL.into());
        }
        let mut progress = lock(&self.progress);
        if progress.phase.is_active() {
            return Err("A search is already running.".into());
        }
        let phase = if config.device == DeviceKind::Gpu { Phase::Preparing } else { Phase::Running };
        let (tx, rx) = mpsc::channel();
        let previous = std::mem::replace(&mut *progress, Progress::new(phase, config.clone(), goal, chance));
        *lock(&self.signal) = Some(tx.clone());

        let (app, state) = (app.clone(), Arc::clone(state));
        let run = move || state.controller.run(&app, &state, config, plan, tx, &rx);
        if let Err(e) = thread::Builder::new().name("search-runner".into()).spawn(run) {
            *progress = previous;
            return Err(format!("Windows could not start the search: {e}"));
        }
        Ok(progress.clone())
    }

    /// The whole life of one search, on its own thread
    fn run(
        &self,
        app: &AppHandle,
        state: &Arc<AppState>,
        config: SearchConfig,
        plan: Plan,
        tx: Sender<Signal>,
        rx: &Receiver<Signal>,
    ) {
        let settings = state.settings();
        let _awake = settings.keep_awake.then(KeepAwake::new);
        let id = now_ms();
        if settings.save_history {
            let entry = HistoryEntry {
                id,
                config: config.clone(),
                started_at: id,
                elapsed_ms: 0,
                attempts: 0,
                found: 0,
                phase: Phase::Running,
            };
            let _ = state.change_history(|h| h.insert(0, entry));
        }

        // Whatever goes wrong in there, the interface must not be left with a search that never ends
        let work = AssertUnwindSafe(|| self.search(app, state, &config, plan, tx, rx));
        let report = catch_unwind(work)
            .unwrap_or_else(|_| Ending::Failed("The search ended unexpectedly.".into()).into());

        *lock(&self.signal) = None;
        let phase = Phase::from(&report.ending);
        let last = self.progress();
        if settings.save_history {
            let _ = state.change_history(|h| {
                if let Some(entry) = h.iter_mut().find(|e| e.id == id) {
                    (entry.elapsed_ms, entry.attempts) = (last.elapsed_ms, last.attempts);
                    (entry.found, entry.phase) = (last.found, phase);
                }
            });
        }
        self.update(app, |p| {
            p.phase = phase;
            p.rate = 0.0;
            p.message = match &report.ending {
                Ending::Failed(e) => Some(e.clone()),
                _ => report.warning,
            };
        });
        if state.settings().notify_finish {
            match report.ending {
                Ending::Complete => notify(app, "Search complete", &wallets_found(last.found)),
                Ending::Failed(e) => notify(app, "The search stopped", &e),
                Ending::Stopped => {} // the user did that
            }
        }
    }

    /// The GPU, ready to search with these settings
    pub fn take_gpu(&self, account: Account, settings: GpuSettings) -> Result<Engine, String> {
        let kept = {
            let mut gpus = lock(&self.gpus);
            let place = gpus.iter().position(|(_, gpu)| gpu.account() == account);
            place.map(|i| gpus.swap_remove(i))
        };
        match kept {
            // The settings do not matter to Falcon
            Some((prepared, gpu)) if prepared == settings || account == Account::Falcon => return Ok(gpu),
            _ => {} // prepared differently, so start again
        }
        // The CUDA bindings panic on some driver problems
        catch_unwind(|| Engine::new(account, settings.into(), 1))
            .unwrap_or_else(|_| Err("CUDA reported an unexpected problem.".into()))
            .map_err(|e| format!("The GPU could not be used. {e}"))
    }

    /// Put the GPU back for the next search
    pub fn keep_gpu(&self, settings: GpuSettings, gpu: Engine) {
        lock(&self.gpus).push((settings, gpu));
    }

    fn search(
        &self,
        app: &AppHandle,
        state: &Arc<AppState>,
        config: &SearchConfig,
        plan: Plan,
        tx: Sender<Signal>,
        rx: &Receiver<Signal>,
    ) -> Report {
        let settings = state.settings().gpu;
        let query = match plan {
            Plan::Ready(query) => query,
            Plan::Phrases(selection) => match query::build(selection, config.account, settings) {
                Ok(phrases) => Query::words(phrases).of(config.account),
                Err(e) => return Ending::Failed(e).into(),
            },
        };
        let mut tracks: Vec<Track> = query
            .targets()
            .into_iter()
            .map(|(name, chance)| Track { name, chance, found_at: 0, wanted: true })
            .collect();
        self.update(app, |p| show_tracks(p, &tracks, 0));

        let device = match config.device {
            DeviceKind::Cpu => Device::Cpu { threads: config.threads },
            DeviceKind::Gpu => match self.take_gpu(config.account, settings) {
                Ok(gpu) => Device::Gpu(gpu),
                Err(e) => return Ending::Failed(e).into(),
            },
        };
        // Stopped while the GPU was being prepared?
        if rx.try_iter().any(|s| matches!(s, Signal::Stop)) {
            if let Device::Gpu(gpu) = device {
                self.keep_gpu(settings, gpu);
            }
            return Ending::Stopped.into();
        }

        let until = match config.stop {
            StopWhen::Count => Until::Found(config.count),
            StopWhen::EachOnce => Until::EachOnce,
            StopWhen::Never => Until::Found(MAX_WALLETS.saturating_sub(lock(&state.vault).len()).max(1)),
        };
        // Runs on the engine's thread: put the wallet in the vault, and pass on its public side
        let on_match = {
            let state = Arc::clone(state);
            move |mut found: Found| {
                let targets = std::mem::take(&mut found.targets);
                let view = lock(&state.vault).add(found);
                let _ = tx.send(Signal::Found(view, targets));
            }
        };
        let search = match Search::start(&query, until, device, on_match) {
            Ok(search) => search,
            Err(e) => return Ending::Failed(e).into(),
        };
        self.update(app, |p| {
            if p.phase == Phase::Preparing {
                p.phase = Phase::Running;
            }
        });

        let (mut found, mut done, mut newest) = (0, 0, None);
        let (mut rate, mut counted, mut measured) = (0.0, 0, Instant::now());
        let mut new: Vec<WalletView> = Vec::new();
        let mut shown: Option<Instant> = None;
        let (mut to_notify, mut notified): (Vec<WalletView>, Option<Instant>) = (Vec::new(), None);
        loop {
            // Look at this first: nothing can be found after it, so the last round misses nothing
            let last = search.is_finished();
            let signal = match rx.recv_timeout(if last { Duration::ZERO } else { TICK }) {
                Ok(signal) => Some(signal),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => {
                    if !last {
                        thread::sleep(TICK);
                    }
                    None
                }
            };
            let (attempts, elapsed) = (search.attempts(), search.elapsed());
            for signal in signal.into_iter().chain(rx.try_iter()) {
                match signal {
                    Signal::Stop => search.stop(),
                    Signal::Found(view, targets) => {
                        newest = Some(view.id);
                        new.push(view);
                        found += 1;
                        for t in targets {
                            tracks[t].found_at = attempts;
                            tracks[t].wanted = config.stop != StopWhen::EachOnce;
                        }
                        done = if config.stop == StopWhen::EachOnce { tracks.iter().filter(|t| !t.wanted).count() } else { found };
                    }
                }
            }

            let since = measured.elapsed();
            let due = since >= REPORT;
            if due {
                let now = (attempts - counted) as f64 / since.as_secs_f64();
                rate = if rate == 0.0 { now } else { rate * 0.7 + now * 0.3 };
                (counted, measured) = (attempts, Instant::now());
            }
            // A new wallet shows up at once, but a flood of them only a few times a second
            let show_new = !new.is_empty() && shown.is_none_or(|t| t.elapsed() >= SHOW);
            if due || last || show_new {
                if !new.is_empty() {
                    let _ = app.emit("wallets-found", &new);
                    to_notify.append(&mut new);
                    shown = Some(Instant::now());
                }
                let secs = elapsed.as_secs_f64();
                self.update(app, |p| {
                    p.attempts = attempts;
                    (p.found, p.done, p.newest) = (found, done, newest);
                    p.rate = rate;
                    p.average_rate = if secs > 0.0 { attempts as f64 / secs } else { 0.0 };
                    p.elapsed_ms = elapsed.as_millis() as u64;
                    show_tracks(p, &tracks, attempts);
                });
                // The last match is covered by the notification at the end, if that is on
                let settings = state.settings();
                let covered = last && settings.notify_finish;
                if !to_notify.is_empty() && !covered && notified.is_none_or(|t| t.elapsed() >= NOTIFY) {
                    if settings.notify_match {
                        match &to_notify[..] {
                            [one] => notify(app, "Matching wallet found", &shorten(&one.address)),
                            many => notify(app, "Matching wallets found", &wallets_found(many.len())),
                        }
                    }
                    to_notify.clear();
                    notified = Some(Instant::now());
                }
            }
            if last {
                break;
            }
        }

        let finished = search.join();
        if let Some(gpu) = finished.gpu {
            self.keep_gpu(settings, gpu);
        }
        let warning = if finished.rejected > 0 {
            Some(format!(
                "{} GPU results failed the check on the CPU and were discarded, so matches may have been missed. \
                 Run the accuracy check on the GPU page, update the NVIDIA driver, or search on the CPU.",
                finished.rejected
            ))
        } else if config.stop == StopWhen::Never && finished.ending == Ending::Complete {
            Some(FULL.into())
        } else {
            None
        };
        Report { ending: finished.ending, warning }
    }
}

/// Fill in the figures for each pattern that is still wanted
fn show_tracks(p: &mut Progress, tracks: &[Track], attempts: u64) {
    let wanted: Vec<&Track> = tracks.iter().filter(|t| t.wanted).collect();
    if wanted.is_empty() {
        return; // everything was found: leave the last figures
    }
    p.chance = odds::chance_of_any(wanted.iter().map(|t| t.chance));
    p.bars = wanted
        .iter()
        .take(MAX_BARS)
        .map(|t| Bar {
            name: t.name.clone(),
            chance: t.chance,
            chance_by_now: odds::chance_by_now(t.chance, attempts.saturating_sub(t.found_at)),
        })
        .collect();
    p.more = wanted.len() - p.bars.len();
}

fn wallets_found(n: usize) -> String {
    if n == 1 { "Found 1 matching wallet.".into() } else { format!("Found {n} matching wallets.") }
}

/// Enough of an address to recognise it. Notifications never contain more than this.
fn shorten(address: &str) -> String {
    match (address.get(..12), address.len().checked_sub(8).and_then(|i| address.get(i..))) {
        (Some(start), Some(end)) => format!("{start}...{end}"),
        _ => address.into(),
    }
}

fn notify(app: &AppHandle, title: &str, body: &str) {
    // Notifications can be turned off in Windows, which is not a problem worth reporting
    let _ = app.notification().builder().title(title).body(body).show();
}
