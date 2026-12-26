//! Tests of the GPU that the user can start: its speed, the fastest settings, and whether its
//! results are right.

use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

use algorand_vanity::{
    diagnostics::{self, CheckStep, Workload, CANCELLED},
    gpu,
    search::Engine,
    Account,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

use crate::{
    model::{GpuSettings, Mode, Place, SearchConfig},
    query::{self, Plan},
    state::{lock, AppState},
    system::KeepAwake,
};

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TestKind {
    /// How fast are the current settings?
    Speed,
    /// Which settings are the fastest?
    Tune,
    /// Are the results right?
    Check,
}

/// The kind of search whose speed is measured
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TestLoad {
    Start,
    End,
    Anywhere,
    Words,
    /// The start of Falcon-1024 addresses
    Falcon,
}

/// Something that was measured or checked
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TestRow {
    name: Option<String>,
    settings: Option<GpuSettings>,
    /// Addresses per second
    rate: Option<f64>,
    detail: Option<String>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Passed,
    Failed,
    Stopped,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GpuTest {
    kind: TestKind,
    load: TestLoad,
    rows: Vec<TestRow>,
    /// How many rows there will be
    steps: usize,
    best: Option<GpuSettings>,
    /// None while it is running
    outcome: Option<Outcome>,
    message: Option<String>,
}

#[derive(Default)]
pub struct Bench {
    test: Mutex<Option<GpuTest>>,
    cancel: AtomicBool,
}

/// Rows of a tuning run that starts with these settings
fn tuning_steps(s: GpuSettings) -> usize {
    let others = |all: &[u32], current: u32| all.iter().filter(|&&v| v != current).count();
    1 + others(gpu::TUNE_WINDOWS, s.window) + others(gpu::TUNE_BATCHES, s.batch) + others(gpu::TUNE_ITERS, s.iters)
}

fn workload(load: TestLoad, settings: GpuSettings) -> Result<Workload, String> {
    let (text, place) = match load {
        TestLoad::Start | TestLoad::Words | TestLoad::Falcon => ("ALGORAND", Place::Start),
        TestLoad::End => ("ALGORANDA", Place::End),
        TestLoad::Anywhere => ("ALGORAND", Place::Anywhere),
    };
    let (mut targets, mut words) = (vec![text.to_string()], None);
    if load == TestLoad::Words {
        let config = SearchConfig { mode: Mode::Words, ..Default::default() };
        let plan = query::plan(&config, settings).map_err(|e| e.into_values().collect::<String>())?;
        if let Plan::Phrases(selection) = plan {
            (targets, words) = (Vec::new(), Some(query::build(selection, Account::Ed25519, settings)?));
        }
    }
    let account = if load == TestLoad::Falcon { Account::Falcon } else { Account::Ed25519 };
    Ok(Workload { account, targets, placement: place.into(), lookalikes: false, words })
}

impl Bench {
    pub fn latest(&self) -> Option<GpuTest> {
        lock(&self.test).clone()
    }

    pub fn is_running(&self) -> bool {
        lock(&self.test).as_ref().is_some_and(|t| t.outcome.is_none())
    }

    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Wait for the test to end, up to a limit
    pub fn wait(&self, limit: Duration) {
        let start = Instant::now();
        while self.is_running() && start.elapsed() < limit {
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn update(&self, app: &AppHandle, change: impl FnOnce(&mut GpuTest)) {
        let mut test = lock(&self.test);
        if let Some(test) = &mut *test {
            change(test);
            let _ = app.emit("gpu-test", &*test);
        }
    }

    pub fn start(&self, app: &AppHandle, state: &Arc<AppState>, kind: TestKind, load: TestLoad) -> Result<GpuTest, String> {
        let _starting = lock(&state.starting);
        if state.controller.is_active() {
            return Err("Stop the search first. It would share the GPU with the test.".into());
        }
        if self.is_running() {
            return Err("A test is already running.".into());
        }
        if kind == TestKind::Tune && load == TestLoad::Falcon {
            return Err("These settings make no difference to Falcon-1024 searches.".into());
        }
        let settings = state.settings().gpu;
        let steps = match kind {
            TestKind::Speed => 1,
            TestKind::Tune => tuning_steps(settings),
            TestKind::Check => 9,
        };
        let test = GpuTest { kind, load, rows: Vec::new(), steps, best: None, outcome: None, message: None };
        self.cancel.store(false, Ordering::Relaxed);
        let previous = lock(&self.test).replace(test.clone());

        let (app, state) = (app.clone(), Arc::clone(state));
        let run = move || {
            let _awake = state.settings().keep_awake.then(KeepAwake::new);
            let bench = &state.bench;
            // The CUDA bindings panic on some driver problems
            let work = AssertUnwindSafe(|| bench.run(&app, &state, kind, load, settings));
            let result = catch_unwind(work).unwrap_or_else(|_| Err("CUDA reported an unexpected problem.".into()));
            bench.update(&app, |t| {
                (t.outcome, t.message) = match result {
                    Ok(()) => (Some(Outcome::Passed), None),
                    Err(e) if e == CANCELLED => (Some(Outcome::Stopped), None),
                    Err(e) => (Some(Outcome::Failed), Some(e)),
                };
            });
        };
        if let Err(e) = thread::Builder::new().name("gpu-test".into()).spawn(run) {
            *lock(&self.test) = previous;
            return Err(format!("Windows could not start the test: {e}"));
        }
        Ok(test)
    }

    fn run(&self, app: &AppHandle, state: &AppState, kind: TestKind, load: TestLoad, settings: GpuSettings) -> Result<(), String> {
        const SECONDS: u64 = 3;
        let measured = |s: gpu::GpuSettings, result: &Result<f64, String>| {
            let row = TestRow {
                name: None,
                settings: (load != TestLoad::Falcon).then(|| s.into()),
                rate: result.as_ref().ok().copied(),
                detail: result.as_ref().err().map(|e| format!("Not possible on this GPU: {e}")),
            };
            self.update(app, |t| t.rows.push(row));
        };
        match kind {
            TestKind::Check => {
                let passed = |step: CheckStep| {
                    if step.number == Some(4) {
                        return; // only the heading of the live searches
                    }
                    let row = TestRow { name: Some(step.name.into()), settings: None, rate: None, detail: Some(step.detail) };
                    self.update(app, |t| t.rows.push(row));
                };
                for account in [Account::Ed25519, Account::Falcon] {
                    let mut gpu = state.controller.take_gpu(account, settings)?;
                    let result = match &mut gpu {
                        Engine::Ed25519(gpu) => diagnostics::check(gpu, &self.cancel, passed),
                        Engine::Falcon(gpu) => diagnostics::check_falcon(gpu).map(passed),
                    };
                    // After a failure, the next search prepares the GPU afresh
                    if result.as_ref().err().is_none_or(|e| e == CANCELLED) {
                        state.controller.keep_gpu(settings, gpu);
                    }
                    result?;
                }
                Ok(())
            }
            TestKind::Speed => {
                let rate = diagnostics::measure(&workload(load, settings)?, settings.into(), SECONDS, &self.cancel)?;
                measured(settings.into(), &Ok(rate));
                Ok(())
            }
            TestKind::Tune => {
                let work = workload(load, settings)?;
                let (best, _) = diagnostics::tune(&work, settings.into(), SECONDS, &self.cancel, measured)?;
                self.update(app, |t| t.best = Some(best.into()));
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_the_steps_of_a_tuning_run() {
        assert_eq!(tuning_steps(GpuSettings::default()), 1 + 4 + 2 + 2);
        assert_eq!(tuning_steps(GpuSettings { iters: 5, batch: 5, window: 5 }), 1 + 5 + 3 + 3);
    }
}
