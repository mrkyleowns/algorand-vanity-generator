use std::{
    fs::{self, File},
    io::BufReader,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
    time::Instant,
};

use clap::Parser;

use algorand_vanity::{
    cpu, diagnostics, falcon_gpu, gpu, lookalike,
    odds::{self, fmt_duration},
    results::{collector, ResultsFile, SaveError},
    search::Engine,
    words, Account, AddressMatch, Placement, SearchPlacement, Shared, ALLOWED_CHARS, ANY_PHRASE, MAX_THREADS,
};

mod tui;

const DEFAULT_PATH: &str = "vanities.json";
const DEFAULT_THREADS: usize = 4;
/// Speed of a Falcon search on an RTX 5090, measured
const FALCON_RATE: f64 = 1e6;
const FALCON_SPEED: &str = "1 million";

/// Static configuration (for display)
pub struct Config {
    pub account: Account,
    pub device: String,
    pub placement: SearchPlacement,
    pub save_path: String,
    /// Replaces the pattern list in the UI (word-list mode)
    pub patterns_label: Option<String>,
    /// Word-list mode: chance that one address starts with any of the phrases
    pub phrase_chance: Option<f64>,
    pub lookalikes: bool,
}

#[derive(Parser, Debug)]
struct Cli {
    /// Vanity strings to search for (or json file path)
    #[clap(num_args = 1.., required_unless_present_any = ["words", "check"])]
    vanities: Vec<String>,

    /// Number of threads (auto detects by default)
    #[clap(short, long)]
    threads: Option<usize>,

    /// Look for match at start of address (default)
    #[clap(short, long, default_value_t = false)]
    start: bool,

    /// Look for match anywhere in address
    #[clap(short, long, default_value_t = false)]
    anywhere: bool,

    /// Look for match at end of address
    #[clap(short, long, default_value_t = false)]
    end: bool,

    /// File path for saving vanity addresses
    #[clap(short, long)]
    path: Option<String>,

    /// Exit after finding each vanity pattern once
    #[clap(short, long, default_value_t = false)]
    once: bool,

    /// Also accept digits that look like letters: A=4 E=3 G=6 S=5 T=7 Z=2
    #[clap(short, long, default_value_t = false)]
    lookalikes: bool,

    /// Make Falcon-1024 accounts, which should withstand quantum computers. Slower. Their recovery
    /// phrases only work in wallets that support this kind of account.
    #[clap(short, long, default_value_t = false)]
    falcon: bool,

    /// Search on the GPU (CUDA) instead of the CPU
    #[clap(short, long, default_value_t = false)]
    gpu: bool,

    /// GPU only: keys per thread per kernel launch (lower this if the display driver resets)
    #[clap(long, default_value_t = 64)]
    gpu_iters: u32,

    /// GPU only: keys sharing one field inversion (1-64). Higher is usually faster up to a point.
    #[clap(long, default_value_t = 64)]
    gpu_batch: u32,

    /// GPU only: window size in bits for the signed-digit lookup table (2-16). Larger means
    /// fewer point additions per key but a bigger table (50 MB at 16). Best when it fits in the
    /// GPU's L2 cache; use --tune to find the best value for your card.
    #[clap(long, default_value_t = 16)]
    gpu_window: u32,

    /// GPU only: search for phrases of common words instead of fixed patterns. Optionally give a
    /// word file (one word per line, most common first) or `bip39`; with no value a built-in list is used.
    #[clap(long, num_args = 0..=1, value_name = "FILE")]
    words: Option<Option<String>>,

    /// Word mode: exact number of letters in every phrase
    #[clap(long, default_value_t = 12)]
    phrase_len: usize,

    /// Word mode: maximum number of words per phrase (1-4)
    #[clap(long, default_value_t = 2)]
    max_parts: usize,

    /// Word mode: shortest word to use
    #[clap(long, default_value_t = 3)]
    min_word_len: usize,

    /// Word mode: use only the first N usable words of the list
    #[clap(long, default_value_t = 5000)]
    max_words: usize,

    /// Word mode: keep function words (the, and, with...) and the built-in blocked-word list
    #[clap(long, default_value_t = false)]
    keep_all_words: bool,

    /// Word mode: refuse to build more phrases than this
    #[clap(long, default_value_t = 100_000_000)]
    max_targets: u64,

    /// GPU only: measure the search speed for SECS seconds, then exit. Nothing is saved.
    #[clap(long, num_args = 0..=1, default_missing_value = "5", value_name = "SECS")]
    bench: Option<u64>,

    /// GPU only: benchmark a range of settings and print the fastest. Nothing is saved.
    #[clap(long, default_value_t = false)]
    tune: bool,

    /// Test the GPU's results thoroughly against independent CPU code, then exit
    #[clap(long, default_value_t = false)]
    check: bool,
}

impl Cli {
    fn account(&self) -> Account {
        if self.falcon { Account::Falcon } else { Account::Ed25519 }
    }

    fn gpu_settings(&self) -> gpu::GpuSettings {
        gpu::GpuSettings { iters: self.gpu_iters, batch: self.gpu_batch, window: self.gpu_window }
    }
}

// ---------------------------------------------------------------------------
// main
// ---------------------------------------------------------------------------

fn main() {
    let mut args = Cli::parse();

    let num_threads = match args.threads {
        Some(t @ 1..=MAX_THREADS) => t,
        Some(0) => {
            eprintln!("Error: 0 threads requested, please select 1 or more");
            return;
        }
        Some(t) => {
            eprintln!("Error: {t} threads requested, please select {MAX_THREADS} or fewer");
            return;
        }
        None => thread::available_parallelism().map_or(DEFAULT_THREADS, |t| t.get()),
    };

    let save_path = args.path.clone().unwrap_or_else(|| DEFAULT_PATH.to_string());

    if args.check {
        if let Err(e) = check(&args) {
            eprintln!("\nCHECK FAILED: {e}");
            std::process::exit(1);
        }
        return;
    }

    if (args.bench.is_some() || args.tune) && !args.gpu {
        eprintln!("Error: --bench and --tune measure the GPU search: add -g");
        return;
    }

    if args.tune && args.falcon {
        eprintln!("Error: --tune is for ordinary addresses: a Falcon search has nothing to set");
        return;
    }

    let words_mode = args.words.is_some();
    if words_mode {
        if !args.gpu {
            eprintln!("Error: word-list mode (--words) needs the GPU: add -g");
            return;
        }
        if !args.vanities.is_empty() {
            eprintln!("Error: give either patterns or --words, not both");
            return;
        }
        if args.lookalikes {
            eprintln!("Error: --lookalikes works with patterns, not with --words");
            return;
        }
        if args.anywhere || args.end {
            eprintln!("Error: word-list mode only checks the start of the address");
            return;
        }
    }

    if !(args.start | args.anywhere | args.end) {
        args.start = true;
    }
    let placement = SearchPlacement {
        start: args.start,
        anywhere: args.anywhere,
        end: args.end,
    };

    if !words_mode {
        // If the first argument is an existing file, load patterns from it as JSON
        if Path::new(&args.vanities[0]).is_file() {
            let parsed = File::open(&args.vanities[0])
                .ok()
                .and_then(|f| serde_json::from_reader::<_, Vec<String>>(BufReader::new(f)).ok());
            match parsed {
                Some(v) => args.vanities = v,
                None => {
                    eprintln!(
                        "Error: unable to parse file as JSON of the form [\"algo\",\"rand\"]"
                    );
                    return;
                }
            }
        }

        for v in args.vanities.iter_mut() {
            *v = v.to_uppercase();
        }

        // Validate patterns
        let mut invalid = false;
        for v in &args.vanities {
            if v.is_empty() || v.len() > 58 {
                eprintln!("Pattern '{v}' must be between 1 and 58 characters");
                invalid = true;
            }
            for c in v.chars() {
                if !ALLOWED_CHARS.contains(c) {
                    eprintln!("Pattern {v} contains '{c}' which can not exist in an Algorand address");
                    invalid = true;
                }
            }
        }
        for v in &args.vanities {
            if !invalid && odds::chance_per_address(v, &placement, args.lookalikes) == 0.0 {
                eprintln!(
                    "Pattern '{v}' can never match there: the last character of an address is always one of {}",
                    odds::LAST_CHARS
                );
                invalid = true;
            }
        }
        if invalid {
            eprintln!("Error: exiting due to invalid pattern(s)");
            return;
        }
    }

    // Word-list mode: build every phrase of common words with the requested total length
    let word_targets: Option<Arc<words::WordTargets>> = match &args.words {
        None => None,
        Some(src) => {
            let text = match src.as_deref() {
                None => words::BUILT_IN.to_string(),
                Some("bip39") => words::bip39_list(),
                Some(path) => match fs::read_to_string(path) {
                    Ok(t) => t,
                    Err(e) => {
                        eprintln!("Error: cannot read word list '{path}': {e}");
                        return;
                    }
                },
            };
            let cfg = words::WordConfig {
                phrase_len: args.phrase_len,
                max_parts: args.max_parts,
                min_word_len: args.min_word_len,
                max_words: args.max_words,
                filter: !args.keep_all_words,
                max_targets: args.max_targets,
            };
            let wt = match words::build(&text, &cfg) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("Error: {e}");
                    return;
                }
            };

            if gpu::too_many_hits(args.account(), wt.keys.len() as f64, wt.key_chars, args.gpu_iters) {
                eprintln!(
                    "Error: with {} phrases a {}-letter phrase is far too easy to hit; \
                     use a larger --phrase-len",
                    wt.keys.len(),
                    wt.phrase_len
                );
                return;
            }
            let p_hit = wt.chance_per_address();
            println!(
                "Word-list mode: {} words -> {} phrases of {} letters ({} words max per phrase)",
                wt.words.len(),
                wt.raw_count,
                wt.phrase_len,
                wt.max_parts
            );
            let (rate, speed) = match args.account() {
                Account::Ed25519 => (6.9e8, "690 million"),
                Account::Falcon => (FALCON_RATE, FALCON_SPEED),
            };
            println!(
                "About 1 in {:.2e} keys is a hit; at {speed} keys/s (RTX 5090) that is roughly {} between hits",
                1.0 / p_hit,
                fmt_duration(1.0 / p_hit / rate)
            );
            Some(Arc::new(wt))
        }
    };

    if args.bench.is_some() || args.tune {
        let secs = args.bench.unwrap_or(3).max(1);
        if let Err(e) = benchmark(&args, &placement, word_targets.as_ref(), secs) {
            eprintln!("Error: benchmark failed: {e}");
        }
        return;
    }

    // Open the results file first, so that a problem with it shows up before the search starts
    let results = match ResultsFile::open(&save_path) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("Error: cannot save to '{save_path}': {e}");
            return;
        }
    };
    if let Some(copy) = &results.repaired {
        eprintln!(
            "Warning: '{save_path}' was cut off, probably by a crash while saving. Every complete match \
             was kept, and the damaged file was copied to '{}'.",
            copy.display()
        );
    }

    let shared = Arc::new(Shared {
        account: args.account(),
        ..Shared::new(args.vanities.clone(), words_mode, args.lookalikes)
    });

    let config = Config {
        account: args.account(),
        device: if args.gpu {
            "GPU (CUDA device 0)".to_string()
        } else {
            format!("CPU ({num_threads} threads)")
        },
        placement: placement.clone(),
        save_path: save_path.clone(),
        patterns_label: word_targets.as_ref().map(|wt| {
            format!("{} phrases of {} letters", wt.raw_count, wt.phrase_len)
        }),
        phrase_chance: word_targets.as_ref().map(|wt| wt.chance_per_address()),
        lookalikes: args.lookalikes,
    };

    // Set up the GPU before the terminal UI takes over the screen
    let mut gpu = if args.gpu {
        match Engine::new(args.account(), args.gpu_settings(), args.vanities.len()) {
            Ok(mut g) => {
                if let Some(wt) = &word_targets {
                    if let Err(e) = g.set_words(Arc::clone(wt)) {
                        eprintln!("Error: could not load the phrase table onto the GPU: {e}");
                        return;
                    }
                }
                Some(g)
            }
            Err(e) => {
                eprintln!("Error: GPU setup failed: {e}");
                return;
            }
        }
    } else {
        None
    };

    let start = Instant::now();
    let (tx, rx) = mpsc::channel::<AddressMatch>();

    let mut workers = Vec::new();
    let mut gpu_handle = None;
    if let Some(mut g) = gpu.take() {
        let shared = shared.clone();
        let tx = tx.clone();
        let placement = placement.clone();
        gpu_handle = Some(thread::spawn(move || {
            let r = g.run(&shared, tx, &placement);
            if r.is_err() {
                shared.keep_alive.store(false, Ordering::Relaxed);
            }
            r
        }));
    } else {
        for _ in 0..num_threads {
            let shared = shared.clone();
            let tx = tx.clone();
            let placement = placement.clone();
            workers.push(thread::spawn(move || cpu::worker(shared, tx, placement)));
        }
    }
    drop(tx); // collector ends once all workers are gone

    // Collector thread (applies --once logic, updates UI state, saves to disk)
    let collector = {
        let shared = shared.clone();
        let path = save_path.clone();
        let once = args.once;
        thread::spawn(move || {
            collector(rx, &shared, results, Path::new(&path), once)
        })
    };

    // UI runs on the main thread
    let ui_result = tui::run(&shared, &config, start);
    shared.keep_alive.store(false, Ordering::Relaxed);

    for w in workers {
        let _ = w.join();
    }
    if let Some(h) = gpu_handle {
        match h.join() {
            Ok(Err(e)) => eprintln!("Error: GPU search stopped: {e}"),
            Err(_) => eprintln!("Error: GPU thread panicked"),
            Ok(Ok(())) => {}
        }
    }
    let collector_result = collector.join();

    if let Err(e) = ui_result {
        eprintln!("Error: terminal UI failed: {e}");
    }
    match collector_result {
        Ok(Err(failure)) => report_save_error(&failure, &save_path),
        Err(_) => eprintln!("Error: collector thread panicked"),
        Ok(Ok(())) => {}
    }

    // Show the latest matches (the 25-word keys are only in the JSON file)
    if let Ok(ui) = shared.ui.lock() {
        let shown = ui.matches.len().min(20);
        if ui.match_count > shown {
            println!("Last {shown} matches:");
        }
        for found in &ui.matches[ui.matches.len() - shown..] {
            println!("{:<24} {}", found.words.as_ref().unwrap_or(&found.target), found.public);
        }
    }

    let rejected = shared.rejected.load(Ordering::Relaxed);
    if rejected > 0 {
        eprintln!(
            "Warning: {rejected} GPU results failed the CPU check and were discarded, so some matches \
             may have been missed. Run with --check to test the GPU."
        );
    }

    let found = shared.ui.lock().map(|u| u.match_count).unwrap_or(0);
    println!(
        "Done. Checked {} addresses, found {} matches (saved in '{}').",
        shared.attempts.load(Ordering::Relaxed),
        found,
        save_path
    );
    if args.falcon && found > 0 {
        println!(
            "These are Falcon-1024 accounts. Import their phrases only as that kind of account: \
             an ordinary Algorand wallet accepts them too, but shows another, empty address."
        );
    }
}

/// Tell the user where matches went that could not be added to the results file. If they could
/// not be saved anywhere, the screen is the last chance to keep them.
fn report_save_error(failure: &SaveError, save_path: &str) {
    let n = failure.matches.len();
    eprintln!("Error: the search stopped because {n} matches could not be saved to '{save_path}': {}", failure.error);
    match &failure.rescued {
        Some(p) => eprintln!("They were saved to '{}' instead.", p.display()),
        None => {
            eprintln!("They could not be saved anywhere else either. COPY THEM NOW, or they are lost:");
            for m in &failure.matches {
                eprintln!("{}\n  {}", m.public, m.mnemonic.expose());
            }
        }
    }
}

// ---------------------------------------------------------------------------
// GPU checks and benchmarks
// ---------------------------------------------------------------------------

fn check(args: &Cli) -> Result<(), String> {
    println!("Checking the GPU against independent CPU code. This takes about half a minute.\n");
    let mut gpu = gpu::Gpu::new(args.gpu_settings(), 4)?;
    diagnostics::check(&mut gpu, &AtomicBool::new(false), |step| match step.number {
        Some(n) => println!("{n}. {}: {}", step.name, step.detail),
        None => println!("   {:<18} {}", step.name, step.detail),
    })?;
    drop(gpu);
    let step = diagnostics::check_falcon(&mut falcon_gpu::FalconGpu::new()?)?;
    println!("5. {}: {}", step.name, step.detail);
    println!("\nAll checks passed: the GPU's results are correct.");
    Ok(())
}

fn benchmark(
    args: &Cli,
    placement: &SearchPlacement,
    word_targets: Option<&Arc<words::WordTargets>>,
    secs: u64,
) -> Result<(), String> {
    let work = diagnostics::Workload {
        account: args.account(),
        targets: args.vanities.clone(),
        placement: placement.clone(),
        lookalikes: args.lookalikes,
        words: word_targets.cloned(),
    };
    let print = |s: gpu::GpuSettings, rate: f64| {
        println!(
            "--gpu-iters {:<4} --gpu-batch {:<3} --gpu-window {:<3} {:>8.1} M keys/s",
            s.iters, s.batch, s.window, rate / 1e6
        );
    };
    let (first, never) = (args.gpu_settings(), AtomicBool::new(false));
    if !args.tune {
        let rate = diagnostics::measure(&work, first, secs, &never)?;
        match work.account {
            Account::Ed25519 => print(first, rate),
            Account::Falcon => println!("Falcon-1024: {:.2} M keys/s", rate / 1e6),
        }
        return Ok(());
    }
    println!("Trying about a dozen settings; each one has to be compiled first, so this takes a few minutes.");
    let (best, rate) = diagnostics::tune(&work, first, secs, &never, |s, result| match result {
        Ok(rate) => print(s, *rate),
        Err(e) => println!("{s:?} skipped: {e}"),
    })?;
    println!(
        "\nFastest: --gpu-iters {} --gpu-batch {} --gpu-window {} ({:.1} M keys/s)",
        best.iters, best.batch, best.window, rate / 1e6
    );
    Ok(())
}
