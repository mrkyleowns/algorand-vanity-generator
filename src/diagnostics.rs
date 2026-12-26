//! Testing the GPU: is it right, how fast is it, and which settings suit it best? Nothing that
//! turns up during these runs is kept.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};

use crate::{
    falcon_gpu::FalconGpu,
    gpu::{Gpu, GpuSettings, TUNE_BATCHES, TUNE_ITERS, TUNE_WINDOWS},
    search::Engine,
    words::WordTargets,
    Account, SearchPlacement, Shared,
};

/// Returned as an error by a run that was asked to stop
pub const CANCELLED: &str = "stopped";

/// A part of `check` that passed
pub struct CheckStep {
    /// Position among the five tests. None for a part of the fourth.
    pub number: Option<u8>,
    pub name: &'static str,
    pub detail: String,
}

fn with_commas(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Wait for `time`, or less if `cancel` is set
fn sleep(time: Duration, cancel: &AtomicBool) {
    let start = Instant::now();
    while !cancel.load(Ordering::Relaxed) {
        let left = time.saturating_sub(start.elapsed());
        if left.is_zero() {
            break;
        }
        thread::sleep(left.min(Duration::from_millis(50)));
    }
}

fn go_on(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) { Err(CANCELLED.into()) } else { Ok(()) }
}

/// Run a real GPU search for `secs` seconds. Returns (CPU-confirmed matches, rejected GPU
/// hits, keys searched).
fn live_search(
    gpu: &mut Gpu,
    placement: &SearchPlacement,
    targets: &[&str],
    lookalikes: bool,
    secs: u64,
    cancel: &AtomicBool,
) -> Result<(u64, u64, u64), String> {
    let targets = targets.iter().map(|t| t.to_string()).collect();
    let shared = Shared { all_hits: true, ..Shared::new(targets, false, lookalikes) };
    let (tx, rx) = mpsc::channel();
    thread::scope(|s| {
        s.spawn(|| {
            sleep(Duration::from_secs(secs), cancel);
            shared.keep_alive.store(false, Ordering::Relaxed);
        });
        gpu.run(&shared, tx, placement)
    })?;
    let attempts = shared.attempts.load(Ordering::Relaxed);
    Ok((rx.try_iter().count() as u64, shared.rejected.load(Ordering::Relaxed), attempts))
}

/// Compare the GPU's results with independent CPU code. Takes about half a minute.
pub fn check(gpu: &mut Gpu, cancel: &AtomicBool, mut passed: impl FnMut(CheckStep)) -> Result<(), String> {
    gpu.clear_words();
    let n = gpu.check_field()? as u64;
    let detail = format!("{} pairs of numbers, including edge cases, match exact big-number results", with_commas(n));
    passed(CheckStep { number: Some(1), name: "Arithmetic", detail });
    go_on(cancel)?;

    let n = gpu.selftest_n(16_384, 262_144)? as u64;
    let detail = format!("{} public keys match the ed25519-dalek library", with_commas(n));
    passed(CheckStep { number: Some(2), name: "Keys", detail });
    go_on(cancel)?;

    let n = 1 << 18;
    let hits = gpu.check_matcher(n)? as u64;
    let detail = format!(
        "{} patterns of 1 to 58 characters, {} of them matches, agree with the CPU",
        with_commas(n as u64),
        with_commas(hits)
    );
    passed(CheckStep { number: Some(3), name: "Matching", detail });
    go_on(cancel)?;

    let detail = "every GPU match must pass the CPU check, at the expected rate".into();
    passed(CheckStep { number: Some(4), name: "Live searches", detail });
    let place = |start, anywhere, end| SearchPlacement { start, anywhere, end };
    // Chance that one key matches: 4 characters at the start for each of 3 patterns; at the
    // end the last character has only 8 possible values; STAGE has 32 look-alike spellings,
    // but at the end its E can not be a 3. ABCDF fits in 53 places, as F can not come last.
    let tests: [(&str, SearchPlacement, &[&str], bool, f64); 5] = [
        ("Start of address", place(true, false, false), &["ABCD", "WXYZ", "2345"], false, 3.0 / 32f64.powi(4)),
        ("End of address", place(false, false, true), &["ABCA"], false, 1.0 / (32f64.powi(3) * 8.0)),
        ("Anywhere", place(false, true, false), &["ABCDF"], false, 53.0 / 32f64.powi(5)),
        ("Look-alikes", place(true, false, false), &["STAGE"], true, 32.0 / 32f64.powi(5)),
        ("Look-alikes at end", place(false, false, true), &["STAGE"], true, 16.0 / (32f64.powi(4) * 8.0)),
    ];
    for (name, placement, targets, lookalikes, chance) in tests {
        let (found, rejected, keys) = live_search(gpu, &placement, targets, lookalikes, 3, cancel)?;
        if rejected > 0 {
            return Err(format!("{rejected} GPU results in the '{name}' search were wrong"));
        }
        go_on(cancel)?;
        let expected = keys as f64 * chance;
        let ratio = found as f64 / expected;
        if !(0.9..=1.1).contains(&ratio) {
            return Err(format!(
                "the '{name}' search found {:.0}% of the expected matches, so some are being missed",
                ratio * 100.0
            ));
        }
        let detail = format!(
            "{} matches, all confirmed by the CPU (expected about {})",
            with_commas(found),
            with_commas(expected as u64)
        );
        passed(CheckStep { number: None, name, detail });
    }
    Ok(())
}

/// The same for searches for Falcon-1024 addresses. Takes a few seconds.
pub fn check_falcon(gpu: &mut FalconGpu) -> Result<CheckStep, String> {
    let n = gpu.check()? as u64;
    let detail = format!("{} addresses match the CPU, and no key is missing", with_commas(n));
    Ok(CheckStep { number: Some(5), name: "Falcon-1024", detail })
}

/// The search whose speed is measured
pub struct Workload {
    pub account: Account,
    pub targets: Vec<String>,
    pub placement: SearchPlacement,
    pub lookalikes: bool,
    /// Word phrases, instead of `targets`
    pub words: Option<Arc<WordTargets>>,
}

/// Search speed, in keys per second
pub fn measure(work: &Workload, settings: GpuSettings, secs: u64, cancel: &AtomicBool) -> Result<f64, String> {
    let mut gpu = Engine::new(work.account, settings, work.targets.len())?;
    if let Some(words) = &work.words {
        gpu.set_words(Arc::clone(words))?;
    }
    let shared =
        Shared { account: work.account, ..Shared::new(work.targets.clone(), work.words.is_some(), work.lookalikes) };
    let (tx, _rx) = mpsc::channel();
    let rate = thread::scope(|s| {
        let timer = s.spawn(|| {
            sleep(Duration::from_secs(1), cancel); // let the clocks settle
            let (t0, n0) = (Instant::now(), shared.attempts.load(Ordering::Relaxed));
            sleep(Duration::from_secs(secs), cancel);
            let n = shared.attempts.load(Ordering::Relaxed) - n0;
            let rate = n as f64 / t0.elapsed().as_secs_f64();
            shared.keep_alive.store(false, Ordering::Relaxed);
            rate
        });
        gpu.run(&shared, tx, &work.placement)?;
        timer.join().map_err(|_| "timer thread panicked".to_string())
    })?;
    go_on(cancel)?;
    Ok(rate)
}

/// Measure a range of settings, one after the other, starting with `first`. Returns the fastest
/// and its speed. `tried` hears about each one.
pub fn tune(
    work: &Workload,
    first: GpuSettings,
    secs: u64,
    cancel: &AtomicBool,
    mut tried: impl FnMut(GpuSettings, &Result<f64, String>),
) -> Result<(GpuSettings, f64), String> {
    let mut run = |s: GpuSettings| {
        let rate = measure(work, s, secs, cancel);
        go_on(cancel)?;
        tried(s, &rate);
        rate
    };
    let (mut best, mut best_rate) = (first, run(first)?);
    // One setting at a time, keeping the best value of each
    let windows = TUNE_WINDOWS.iter().map(|&w| (None, None, Some(w)));
    let batches = TUNE_BATCHES.iter().map(|&b| (None, Some(b), None));
    let iters = TUNE_ITERS.iter().map(|&i| (Some(i), None, None));
    for (i, b, w) in windows.chain(batches).chain(iters) {
        let next = GpuSettings {
            iters: i.unwrap_or(best.iters),
            batch: b.unwrap_or(best.batch),
            window: w.unwrap_or(best.window),
        };
        if next == best {
            continue;
        }
        match run(next) {
            Ok(rate) if rate > best_rate => (best, best_rate) = (next, rate),
            Err(e) if e == CANCELLED => return Err(e),
            _ => {} // slower, or not possible on this card
        }
    }
    Ok((best, best_rate))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_get_commas() {
        assert_eq!([0, 999, 1000, 1234567].map(with_commas), ["0", "999", "1,000", "1,234,567"]);
    }

    #[test]
    fn a_wait_can_be_cut_short() {
        let start = Instant::now();
        sleep(Duration::from_secs(60), &AtomicBool::new(true));
        sleep(Duration::from_millis(1), &AtomicBool::new(false));
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
