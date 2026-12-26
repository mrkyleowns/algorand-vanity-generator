//! A search that runs in the background: start it, watch its counter, stop it. Matches are
//! handed over as they are found, and nothing is written to disk.

use std::{
    collections::HashSet,
    ops::Range,
    sync::{
        atomic::Ordering,
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::{
    check_address, cpu,
    falcon_gpu::FalconGpu,
    gpu::{Gpu, GpuSettings, MAX_TARGETS},
    matching::Edge,
    odds, words::WordTargets, Account, AddressMatch, Placement,
    SearchPlacement, Shared, ALLOWED_CHARS,
};

/// Characters in an address
const ADDRESS_LEN: usize = 58;

/// What a search looks for
#[derive(Clone, Debug)]
pub struct Query {
    account: Account,
    goal: Goal,
    /// Digits that look like a letter of the text count as that letter
    lookalikes: bool,
}

#[derive(Clone, Debug)]
enum Goal {
    /// Text at the start of the address, at the end, or both at once
    Ends { prefix: String, suffix: String },
    /// Any of several patterns
    Patterns { list: Vec<String>, placement: SearchPlacement },
    /// Any phrase made of the words of a list, at the start of the address
    Words(Arc<WordTargets>),
}

/// Why a prefix and suffix can not be searched for, in words for the user
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EndsErrors {
    pub prefix: Option<String>,
    pub suffix: Option<String>,
    /// A problem with the two together
    pub both: Option<String>,
}

/// Addresses only contain capitals, so lowercase input is converted
fn check_text(text: &str) -> Result<String, String> {
    let upper = text.to_ascii_uppercase();
    if let Some(c) = upper.chars().find(|&c| !ALLOWED_CHARS.contains(c)) {
        return Err(match c {
            '0' | '1' | '8' | '9' => {
                format!("Addresses never contain the digit {c}. Use the letters A-Z and the digits 2-7.")
            }
            c if c.is_whitespace() => "Addresses can't contain spaces.".into(),
            c => format!("Addresses can't contain '{c}'. Use the letters A-Z and the digits 2-7."),
        });
    }
    if upper.len() > ADDRESS_LEN {
        return Err(format!("An address has only {ADDRESS_LEN} characters."));
    }
    Ok(upper)
}

fn chance_at(edge: &Edge, lookalikes: bool) -> f64 {
    odds::chance_per_address(&edge.text, &edge.placement(), lookalikes)
}

/// An address as it matches a query
struct Matched {
    /// Which of the query's targets
    targets: Vec<usize>,
    /// The characters that match
    spans: Vec<Range<usize>>,
}

impl Query {
    pub fn ends(prefix: &str, suffix: &str, lookalikes: bool) -> Result<Self, EndsErrors> {
        let mut errors = EndsErrors::default();
        let mut check = |text: &str, error: fn(&mut EndsErrors) -> &mut Option<String>| {
            check_text(text.trim()).unwrap_or_else(|e| {
                *error(&mut errors) = Some(e);
                String::new()
            })
        };
        let prefix = check(prefix, |e| &mut e.prefix);
        let suffix = check(suffix, |e| &mut e.suffix);
        if !suffix.is_empty() && chance_at(&Edge { text: suffix.clone(), at_end: true }, lookalikes) == 0.0 {
            errors.suffix = Some("An address always ends in A, E, I, M, Q, U, Y or 4, so this can never match.".into());
        }
        if errors != EndsErrors::default() {
            return Err(errors);
        }
        if prefix.is_empty() && suffix.is_empty() {
            errors.both = Some("Enter a prefix, a suffix, or both.".into());
        } else if prefix.len() + suffix.len() > ADDRESS_LEN {
            errors.both = Some(format!("Together these are longer than an address, which has {ADDRESS_LEN} characters."));
        }
        if errors != EndsErrors::default() {
            return Err(errors);
        }
        Ok(Query { account: Account::default(), goal: Goal::Ends { prefix, suffix }, lookalikes })
    }

    /// Search for any of these patterns. The error is in words for the user.
    pub fn patterns<S: AsRef<str>>(list: &[S], placement: SearchPlacement, lookalikes: bool) -> Result<Self, String> {
        let mut checked: Vec<String> = Vec::new();
        let mut known = HashSet::new();
        for text in list.iter().map(|t| t.as_ref().trim()).filter(|t| !t.is_empty()) {
            // Long text could be anything, so it is not repeated in full
            let name = || {
                let start: String = text.chars().take(20).collect();
                if start.len() < text.len() { format!("{start}...") } else { start }
            };
            let pattern = check_text(text).map_err(|e| format!("{}: {e}", name()))?;
            if odds::chance_per_address(&pattern, &placement, lookalikes) == 0.0 {
                return Err(format!(
                    "{}: an address always ends in A, E, I, M, Q, U, Y or 4, so this can never match there.",
                    name()
                ));
            }
            if known.insert(pattern.clone()) {
                checked.push(pattern);
            }
        }
        if checked.is_empty() {
            return Err("Enter at least one pattern.".into());
        }
        Ok(Query { account: Account::default(), goal: Goal::Patterns { list: checked, placement }, lookalikes })
    }

    pub fn words(targets: Arc<WordTargets>) -> Self {
        Query { account: Account::default(), goal: Goal::Words(targets), lookalikes: false }
    }

    /// The same search, for addresses of this kind of account
    pub fn of(self, account: Account) -> Self {
        Query { account, ..self }
    }

    /// The things that are counted separately, with the chance that one random address matches
    /// each: every pattern, or else the search as a whole.
    pub fn targets(&self) -> Vec<(String, f64)> {
        match &self.goal {
            Goal::Ends { prefix, suffix } => {
                let chance = self.edges().iter().map(|e| chance_at(e, self.lookalikes)).product();
                vec![(format!("{prefix}...{suffix}"), chance)]
            }
            Goal::Patterns { list, placement } => list
                .iter()
                .map(|t| (t.clone(), odds::chance_per_address(t, placement, self.lookalikes)))
                .collect(),
            Goal::Words(targets) => vec![("Any phrase".into(), targets.chance_per_address())],
        }
    }

    /// Prefix and suffix, without an empty one
    fn edges(&self) -> Vec<Edge> {
        let Goal::Ends { prefix, suffix } = &self.goal else { return Vec::new() };
        let edge = |text: &str, at_end| (!text.is_empty()).then(|| Edge { text: text.into(), at_end });
        [edge(prefix, false), edge(suffix, true)].into_iter().flatten().collect()
    }

    /// The end to search for, and the one to check on whatever that finds. A GPU launch reports
    /// about a thousand hits at most, so the first must not match much more often than that.
    /// Four characters are plenty, and the start is the fastest place to search.
    fn plan(&self) -> (Edge, Option<Edge>) {
        let mut edges = self.edges();
        let chance = |e: &Edge| chance_at(e, self.lookalikes);
        const PLENTY: f64 = 1.0 / (32u64 * 32 * 32 * 32) as f64;
        if edges.len() == 2 && chance(&edges[0]) > PLENTY && chance(&edges[1]) < chance(&edges[0]) {
            edges.swap(0, 1);
        }
        let mut edges = edges.into_iter();
        (edges.next().expect("one end is never empty"), edges.next())
    }

    /// How the search threads see this query: what to look for, and where
    fn work(&self) -> (Shared, SearchPlacement) {
        let shared = |targets, words| Shared { account: self.account, ..Shared::new(targets, words, self.lookalikes) };
        match &self.goal {
            Goal::Ends { .. } => {
                let (first, also) = self.plan();
                let placement = first.placement();
                (Shared { also, ..shared(vec![first.text], false) }, placement)
            }
            Goal::Patterns { list, placement } => (shared(list.clone(), false), placement.clone()),
            Goal::Words(_) => (shared(Vec::new(), true), Edge { text: String::new(), at_end: false }.placement()),
        }
    }

    /// Everything in the query that this address matches, the rarest first
    fn matches(&self, address: &str) -> Matched {
        match &self.goal {
            Goal::Ends { prefix, suffix } => {
                let spans = [Placement::Start.span(prefix.len()), Placement::End.span(suffix.len())];
                Matched { targets: vec![0], spans: spans.into_iter().filter(|s| !s.is_empty()).collect() }
            }
            Goal::Patterns { list, placement } => {
                let mut found: Vec<(usize, Range<usize>, f64)> = Vec::new();
                for (i, text) in list.iter().enumerate() {
                    let places = check_address(address, std::slice::from_ref(text), placement, self.lookalikes);
                    for (_, place) in places.into_iter().flatten() {
                        found.push((i, place.span(text.len()), odds::chance_per_address(text, placement, self.lookalikes)));
                    }
                }
                found.sort_by(|a, b| a.2.total_cmp(&b.2));
                let mut targets: Vec<usize> = found.iter().map(|f| f.0).collect();
                targets.dedup();
                Matched { targets, spans: found.into_iter().map(|f| f.1).collect() }
            }
            Goal::Words(targets) => Matched { targets: vec![0], spans: vec![0..targets.phrase_len] },
        }
    }

    /// How one of the targets is written down where wallets are listed: ALGO... at the start,
    /// ...ALGO at the end, and ...ALGO... in between
    fn label(&self, address: &str, target: usize) -> String {
        let Goal::Patterns { list, placement } = &self.goal else { return self.targets()[target].0.clone() };
        let text = &list[target];
        let places = check_address(address, std::slice::from_ref(text), placement, self.lookalikes);
        match places.and_then(|p| p.first().map(|p| p.1)) {
            Some(Placement::Start) | Some(Placement::Anywhere(0)) => format!("{text}..."),
            Some(Placement::End) => format!("...{text}"),
            _ => format!("...{text}..."),
        }
    }
}

/// A wallet that a search found
pub struct Found {
    /// As the command-line program saves it. With several matching patterns, the rarest.
    pub wallet: AddressMatch,
    /// What matches, for people, such as "ALGO..." or "LETTERS RAP"
    pub label: String,
    /// The characters of the address that match
    pub spans: Vec<Range<usize>>,
    /// Which of `Query::targets` it matches
    pub targets: Vec<usize>,
}

/// When a search ends by itself
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Until {
    /// This many addresses were found
    Found(usize),
    /// Every pattern was found once
    EachOnce,
}

/// Decides which matches count, and when there are enough
struct Tally {
    query: Query,
    until: Until,
    /// Targets still wanted (only for `EachOnce`)
    wanted: HashSet<usize>,
    /// Addresses already passed on. One that matches several patterns arrives once for each.
    known: HashSet<String>,
}

impl Tally {
    fn new(query: Query, until: Until) -> Self {
        let wanted = (0..query.targets().len()).collect();
        Tally { query, until, wanted, known: HashSet::new() }
    }

    fn complete(&self) -> bool {
        match self.until {
            Until::Found(n) => self.known.len() >= n,
            Until::EachOnce => self.wanted.is_empty(),
        }
    }

    /// None if this match is not needed. Then it is wiped and dropped.
    fn add(&mut self, mut wallet: AddressMatch) -> Option<Found> {
        if self.complete() || self.known.contains(&wallet.public) {
            return None;
        }
        let Matched { mut targets, spans } = self.query.matches(&wallet.public);
        if self.until == Until::EachOnce {
            targets.retain(|t| self.wanted.remove(t));
        }
        if targets.is_empty() {
            return None;
        }
        self.known.insert(wallet.public.clone());
        let label = match &wallet.words {
            Some(words) => words.clone(),
            None => targets.iter().map(|&t| self.query.label(&wallet.public, t)).collect::<Vec<_>>().join(" and "),
        };
        match &self.query.goal {
            Goal::Ends { prefix, suffix } => {
                (wallet.target, wallet.placement) = match (prefix.is_empty(), suffix.is_empty()) {
                    (false, true) => (prefix.clone(), Placement::Start),
                    (true, _) => (suffix.clone(), Placement::End),
                    (false, false) => (label.clone(), Placement::Start),
                }
            }
            Goal::Patterns { list, placement } => {
                let text = &list[targets[0]];
                let places = check_address(&wallet.public, std::slice::from_ref(text), placement, self.query.lookalikes);
                if let Some((target, place)) = places.and_then(|p| p.into_iter().next()) {
                    (wallet.target, wallet.placement) = (target, place);
                }
            }
            Goal::Words(_) => {}
        }
        Some(Found { wallet, label, spans, targets })
    }

    /// Patterns that the search threads should still look for
    fn still_wanted(&self) -> Option<Vec<String>> {
        let Goal::Patterns { list, .. } = &self.query.goal else { return None };
        Some(list.iter().enumerate().filter(|(i, _)| self.wanted.contains(i)).map(|(_, t)| t.clone()).collect())
    }
}

/// A GPU that is ready to search for one kind of account
pub enum Engine {
    Ed25519(Box<Gpu>),
    Falcon(Box<FalconGpu>),
}

impl Engine {
    /// The settings are for ordinary accounts. A Falcon search finds its own.
    pub fn new(account: Account, settings: GpuSettings, n_targets: usize) -> Result<Self, String> {
        if n_targets > MAX_TARGETS {
            return Err(format!("GPU mode supports at most {MAX_TARGETS} patterns"));
        }
        Ok(match account {
            Account::Ed25519 => Engine::Ed25519(Box::new(Gpu::new(settings, n_targets)?)),
            Account::Falcon => Engine::Falcon(Box::new(FalconGpu::new()?)),
        })
    }

    pub fn account(&self) -> Account {
        match self {
            Engine::Ed25519(_) => Account::Ed25519,
            Engine::Falcon(_) => Account::Falcon,
        }
    }

    pub fn set_words(&mut self, targets: Arc<WordTargets>) -> Result<(), String> {
        match self {
            Engine::Ed25519(gpu) => gpu.set_words(targets),
            Engine::Falcon(gpu) => gpu.set_words(targets),
        }
    }

    pub fn clear_words(&mut self) {
        match self {
            Engine::Ed25519(gpu) => gpu.clear_words(),
            Engine::Falcon(gpu) => gpu.clear_words(),
        }
    }

    /// Search until `shared` says to stop
    pub fn run(&mut self, shared: &Shared, tx: Sender<AddressMatch>, placement: &SearchPlacement) -> Result<(), String> {
        match self {
            Engine::Ed25519(gpu) => gpu.run(shared, tx, placement),
            Engine::Falcon(gpu) => gpu.run(shared, tx, placement),
        }
    }
}

pub enum Device {
    Cpu { threads: usize },
    /// For the kind of account that the query asks for
    Gpu(Engine),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ending {
    /// Everything asked for was found
    Complete,
    Stopped,
    Failed(String),
}

pub struct Finished {
    pub ending: Ending,
    pub elapsed: Duration,
    pub attempts: u64,
    /// GPU hits that failed the CPU check: always 0 unless the GPU miscalculates
    pub rejected: u64,
    /// The GPU, ready for another search
    pub gpu: Option<Engine>,
}

/// A running search. Dropping it stops the search.
pub struct Search {
    shared: Arc<Shared>,
    started: Instant,
    supervisor: Option<JoinHandle<Finished>>,
}

/// Stops the other threads if the current one panics
struct StopOnPanic(Arc<Shared>);

impl Drop for StopOnPanic {
    fn drop(&mut self) {
        if thread::panicking() {
            self.0.keep_alive.store(false, Ordering::Relaxed);
        }
    }
}

/// Let other programs, and this one's own window, go before the current thread
#[cfg(windows)]
pub(crate) fn run_in_background() {
    const THREAD_PRIORITY_BELOW_NORMAL: i32 = -1;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThread() -> *mut std::ffi::c_void;
        fn SetThreadPriority(thread: *mut std::ffi::c_void, priority: i32) -> i32;
    }
    // Sound: GetCurrentThread returns a constant that is valid for the calling thread
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
}

#[cfg(not(windows))]
pub(crate) fn run_in_background() {}

type Worker = JoinHandle<Result<Option<Engine>, String>>;

fn spawn_workers(
    device: Device,
    shared: &Arc<Shared>,
    placement: &SearchPlacement,
) -> Result<(Vec<Worker>, Receiver<AddressMatch>), String> {
    let (tx, rx) = mpsc::channel();
    let mut workers: Vec<Worker> = Vec::new();
    let mut spawn = |name: String, work: Box<dyn FnOnce() -> Result<Option<Engine>, String> + Send>| {
        let guard = StopOnPanic(Arc::clone(shared));
        let worker = thread::Builder::new().name(name).spawn(move || {
            let _guard = guard;
            work()
        });
        match worker {
            Ok(w) => {
                workers.push(w);
                Ok(())
            }
            Err(e) => {
                shared.keep_alive.store(false, Ordering::Relaxed);
                Err(format!("Windows could not start a search thread: {e}"))
            }
        }
    };
    match device {
        Device::Cpu { threads } => {
            for i in 0..threads.max(1) {
                let (shared, tx, placement) = (Arc::clone(shared), tx.clone(), placement.clone());
                spawn(
                    format!("search-{i}"),
                    Box::new(move || {
                        run_in_background();
                        cpu::worker(shared, tx, placement);
                        Ok(None)
                    }),
                )?;
            }
        }
        Device::Gpu(mut gpu) => {
            let (shared, tx, placement) = (Arc::clone(shared), tx.clone(), placement.clone());
            spawn(
                "search-gpu".into(),
                Box::new(move || gpu.run(&shared, tx, &placement).map(|()| Some(gpu))),
            )?;
        }
    }
    Ok((workers, rx))
}

impl Search {
    /// Search in the background until there are enough matches or `stop` is called. `on_match`
    /// gets each wallet once, straight away, on another thread, and never more than wanted.
    pub fn start(
        query: &Query,
        until: Until,
        mut device: Device,
        mut on_match: impl FnMut(Found) + Send + 'static,
    ) -> Result<Self, String> {
        if matches!(&device, Device::Gpu(gpu) if gpu.account() != query.account) {
            return Err("The GPU was prepared for another kind of account.".into());
        }
        match (&mut device, &query.goal) {
            (Device::Gpu(gpu), Goal::Words(targets)) => gpu
                .set_words(Arc::clone(targets))
                .map_err(|e| format!("The phrases could not be loaded onto the GPU: {e}"))?,
            (Device::Gpu(gpu), _) => gpu.clear_words(),
            (Device::Cpu { .. }, Goal::Words(_)) => return Err("Word phrases can only be searched for on the GPU.".into()),
            _ => {}
        }
        let (shared, placement) = query.work();
        let (shared, mut tally) = (Arc::new(shared), Tally::new(query.clone(), until));
        let started = Instant::now();
        let (workers, rx) = spawn_workers(device, &shared, &placement)?;

        let supervisor = {
            let shared = Arc::clone(&shared);
            move || {
                let _guard = StopOnPanic(Arc::clone(&shared));
                // Ends when every worker is gone
                for m in rx {
                    let Some(found) = tally.add(m) else { continue };
                    on_match(found);
                    if tally.complete() {
                        shared.keep_alive.store(false, Ordering::Relaxed);
                    } else if until == Until::EachOnce {
                        if let (Some(wanted), Ok(mut targets)) = (tally.still_wanted(), shared.targets.write()) {
                            *targets = wanted;
                        }
                    }
                }
                let elapsed = started.elapsed();
                let (mut gpu, mut failure) = (None, None);
                for w in workers {
                    match w.join() {
                        Ok(Ok(g)) => gpu = gpu.or(g),
                        Ok(Err(e)) => failure = Some(e),
                        Err(_) => failure = Some("A search thread crashed.".into()),
                    }
                }
                let ending = match failure {
                    _ if tally.complete() => Ending::Complete,
                    Some(e) => Ending::Failed(e),
                    None => Ending::Stopped,
                };
                if let Some(gpu) = &mut gpu {
                    gpu.clear_words(); // a phrase table can take gigabytes
                }
                Finished {
                    ending,
                    elapsed,
                    attempts: shared.attempts.load(Ordering::Relaxed),
                    rejected: shared.rejected.load(Ordering::Relaxed),
                    gpu,
                }
            }
        };
        match thread::Builder::new().name("search-supervisor".into()).spawn(supervisor) {
            Ok(handle) => Ok(Search { shared, started, supervisor: Some(handle) }),
            Err(e) => {
                shared.keep_alive.store(false, Ordering::Relaxed);
                Err(format!("Windows could not start the search: {e}"))
            }
        }
    }

    /// Addresses checked so far
    pub fn attempts(&self) -> u64 {
        self.shared.attempts.load(Ordering::Relaxed)
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    /// Ask the search to stop. Returns at once; the threads end within milliseconds.
    pub fn stop(&self) {
        self.shared.keep_alive.store(false, Ordering::Relaxed);
    }

    pub fn is_finished(&self) -> bool {
        self.supervisor.as_ref().is_none_or(|s| s.is_finished())
    }

    /// Wait for the search to end
    pub fn join(mut self) -> Finished {
        let supervisor = self.supervisor.take().expect("only join takes the supervisor");
        supervisor.join().unwrap_or_else(|_| Finished {
            ending: Ending::Failed("The search crashed.".into()),
            elapsed: self.started.elapsed(),
            attempts: self.attempts(),
            rejected: 0,
            gpu: None,
        })
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        address::{address_of, entropy_of},
        falcon,
        words::{self, WordConfig},
    };

    const START: SearchPlacement = SearchPlacement { start: true, anywhere: false, end: false };
    const END: SearchPlacement = SearchPlacement { start: false, anywhere: false, end: true };
    const EITHER: SearchPlacement = SearchPlacement { start: true, anywhere: false, end: true };
    const ANYWHERE: SearchPlacement = SearchPlacement { start: false, anywhere: true, end: false };

    fn ends(prefix: &str, suffix: &str) -> Query {
        Query::ends(prefix, suffix, false).unwrap()
    }

    /// The address that a wallet shows for a phrase, for this kind of account
    fn right_address(account: Account, phrase: &str) -> String {
        match account {
            Account::Ed25519 => address_of(phrase),
            Account::Falcon => falcon::address(&entropy_of(phrase)).unwrap(),
        }
    }

    /// Run a search to its end and check every wallet it finds
    fn find(q: &Query, until: Until, device: Device) -> (Vec<Found>, Finished) {
        let (tx, rx) = mpsc::channel();
        let search = Search::start(q, until, device, move |m| tx.send(m).unwrap()).unwrap();
        let finished = search.join();
        let found: Vec<Found> = rx.iter().collect();
        for f in &found {
            let address = &f.wallet.public;
            assert_eq!(address.len(), 58);
            assert_eq!(f.wallet.account, q.account);
            assert_eq!(&right_address(q.account, f.wallet.mnemonic.expose()), address);
            assert!(!f.spans.is_empty() && !f.targets.is_empty());
            // The part that is said to match is the text, or a look-alike of it
            let plain = |s: &str| -> String {
                s.bytes().map(|c| (b'A'..=b'Z').find(|&l| crate::lookalike(l) == Some(c)).unwrap_or(c) as char).collect()
            };
            match &q.goal {
                Goal::Ends { prefix, suffix } => {
                    let same = |a: &str, b: &str| if q.lookalikes { plain(a) == plain(b) } else { a == b };
                    assert!(same(&address[..prefix.len()], prefix) && same(&address[58 - suffix.len()..], suffix));
                }
                Goal::Patterns { list, .. } => {
                    let text = &address[f.spans[0].clone()];
                    let wanted = &list[f.targets[0]];
                    assert!(if q.lookalikes { plain(text) == plain(wanted) } else { text == wanted }, "{address} {wanted}");
                    assert_eq!(&f.wallet.target, wanted);
                    assert_eq!(f.wallet.placement.span(wanted.len()), f.spans[0]);
                }
                Goal::Words(_) => assert_eq!(address[f.spans[0].clone()], f.label.replace(' ', "")),
            }
        }
        let unique: HashSet<&str> = found.iter().map(|f| f.wallet.public.as_str()).collect();
        assert_eq!(unique.len(), found.len());
        (found, finished)
    }

    #[test]
    fn explains_impossible_searches() {
        fn errors(prefix: &str, suffix: &str) -> EndsErrors {
            Query::ends(prefix, suffix, false).unwrap_err()
        }
        assert!(errors("", " ").both.unwrap().contains("prefix, a suffix, or both"));
        assert!(errors("ALG0", "").prefix.unwrap().contains("digit 0"));
        assert!(errors("AL GO", "").prefix.unwrap().contains("spaces"));
        assert!(errors("AL-GO", "").prefix.unwrap().contains("'-'"));
        assert!(errors("STRA\u{df}E", "").prefix.unwrap().contains("'\u{df}'"));
        assert!(errors("", "MOON").suffix.unwrap().contains("ends in A, E"));
        assert!(errors(&"A".repeat(59), "").prefix.unwrap().contains("58"));
        assert!(errors(&"A".repeat(30), &"A".repeat(29)).both.unwrap().contains("longer"));
        let two = errors("a1", "moon");
        assert!(two.prefix.is_some() && two.suffix.is_some());

        let refused = |list: &[&str], place| Query::patterns(list, place, true).unwrap_err();
        assert!(refused(&[" ", ""], START).contains("at least one"));
        assert!(refused(&["ALGO", "R0CKS"], START).starts_with("R0CKS: "));
        assert!(refused(&["ALGO"], END).contains("never match there"));
        assert!(Query::patterns(&["ALGO"], EITHER, false).is_ok());
        let long = refused(&[&"abandon ".repeat(25)], START);
        assert!(long.starts_with("abandon abandon aban...: "), "{long}");
    }

    #[test]
    fn small_letters_and_repeats_are_tidied_up() {
        let q = ends(" algo ", "a2a");
        assert_eq!(q.targets()[0].0, "ALGO...A2A");
        let q = Query::patterns(&["algo", "ALGO ", "Rand"], START, false).unwrap();
        assert_eq!(q.targets().into_iter().map(|t| t.0).collect::<Vec<_>>(), ["ALGO", "RAND"]);
    }

    #[test]
    fn chances() {
        let close = |a: f64, b: f64| assert!((a / b - 1.0).abs() < 1e-9, "{a} is not {b}");
        let chance = |q: Query| q.targets()[0].1;
        close(chance(ends("ALGO", "")), 32f64.powi(-4));
        close(chance(ends("", "ALGA")), 32f64.powi(-3) / 8.0);
        close(chance(ends("AL", "GA")), 32f64.powi(-3) / 8.0); // both ends multiply
        close(chance(Query::ends("ALGO", "", true).unwrap()), 4.0 * 32f64.powi(-4)); // A and G
        close(chance(Query::patterns(&["ALGO"], EITHER, false).unwrap()), 32f64.powi(-4)); // no address ends in O
    }

    #[test]
    fn searches_for_the_better_end_first() {
        let first = |p, s| ends(p, s).plan().0.text;
        assert_eq!(first("AB", "CDEA"), "CDEA"); // two characters are too common for the GPU
        assert_eq!(first("ABCD", "EFGHA"), "ABCD"); // four are enough, and the start is faster
        assert_eq!(first("ABC", "A"), "ABC");
        assert_eq!(ends("", "CDEA").plan(), (Edge { text: "CDEA".into(), at_end: true }, None));
        // Look-alikes make STAG match 16 times as often
        assert_eq!(Query::ends("STAG", "BCDFQ", true).unwrap().plan().0.text, "BCDFQ");
    }

    #[test]
    fn finds_exactly_as_many_as_asked() {
        let patterns = |list: &[&str], place, look| Query::patterns(list, place, look).unwrap();
        for (q, limit) in [
            (ends("AL", ""), 25),
            (ends("", "GA"), 25),
            (ends("A", "GA"), 5),
            (Query::ends("SE", "A", true).unwrap(), 15),
            (patterns(&["AL", "GO", "R"], START, false), 40),
            (patterns(&["BA", "Q"], END, false), 40),
            (patterns(&["BA", "Q"], EITHER, false), 40),
            (patterns(&["LGO", "ZZ"], ANYWHERE, false), 40),
            (patterns(&["TEA"], ANYWHERE, true), 40),
        ] {
            let (found, finished) = find(&q, Until::Found(limit), Device::Cpu { threads: 4 });
            assert_eq!(found.len(), limit);
            assert_eq!(finished.ending, Ending::Complete);
        }
    }

    #[test]
    fn finds_falcon_accounts() {
        let patterns = |list: &[&str], place, look| Query::patterns(list, place, look).unwrap();
        for (q, limit) in [
            (ends("AL", ""), 5),
            (ends("A", "A"), 5),
            (Query::ends("SE", "A", true).unwrap(), 3),
            (patterns(&["AL", "GO", "R"], EITHER, false), 10),
            (patterns(&["TEA"], ANYWHERE, true), 10),
        ] {
            let limit = if cfg!(debug_assertions) { 1 } else { limit }; // unoptimised code is slow
            let (found, finished) = find(&q.of(Account::Falcon), Until::Found(limit), Device::Cpu { threads: 4 });
            assert_eq!((found.len(), finished.ending), (limit, Ending::Complete));
            assert!(finished.attempts > 0);
        }
    }

    #[test]
    fn finds_each_pattern_once() {
        for account in [Account::Ed25519, Account::Falcon] {
            let q = Query::patterns(&["A", "AL", "Q", "ZZ"], START, false).unwrap().of(account);
            let (found, finished) = find(&q, Until::EachOnce, Device::Cpu { threads: 4 });
            assert_eq!(finished.ending, Ending::Complete);
            let mut targets: Vec<usize> = found.iter().flat_map(|f| f.targets.clone()).collect();
            targets.sort_unstable();
            assert_eq!(targets, [0, 1, 2, 3]); // AL can count for A as well, but nothing counts twice
        }
    }

    #[test]
    fn one_address_with_several_matches_is_one_wallet() {
        let q = Query::patterns(&["A", "ABC", "QQ", "Y"], EITHER, false).unwrap();
        let address = format!("ABC{}Y", "Q".repeat(54));
        let wallet = |target: &str| AddressMatch {
            account: Account::Ed25519,
            target: target.into(),
            public: address.clone(),
            mnemonic: "test".into(),
            placement: Placement::Start,
            words: None,
        };
        let mut tally = Tally::new(q.clone(), Until::Found(5));
        let found = tally.add(wallet("A")).unwrap();
        assert_eq!(found.label, "ABC... and A... and ...Y");
        assert_eq!((found.wallet.target.as_str(), found.targets), ("ABC", vec![1, 0, 3]));
        assert_eq!(found.spans, [0..3, 0..1, 57..58]);
        assert!(tally.add(wallet("ABC")).is_none());

        let mut tally = Tally::new(q, Until::EachOnce);
        tally.wanted.remove(&1);
        assert_eq!(tally.add(wallet("A")).unwrap().label, "A... and ...Y");
        assert_eq!(tally.still_wanted().unwrap(), ["QQ"]);
    }

    #[test]
    fn stops_quickly() {
        for account in [Account::Ed25519, Account::Falcon] {
            stops_quickly_for(account);
        }
    }

    fn stops_quickly_for(account: Account) {
        let q = ends("ABCDEFGHIJKL", "").of(account);
        let search = Search::start(&q, Until::Found(1), Device::Cpu { threads: 2 }, |_| ()).unwrap();
        while search.attempts() == 0 {
            thread::sleep(Duration::from_millis(1));
        }
        assert!(!search.is_finished());
        let stopping = Instant::now();
        search.stop();
        let finished = search.join();
        assert!(stopping.elapsed() < Duration::from_secs(2), "{:?}", stopping.elapsed());
        assert_eq!(finished.ending, Ending::Stopped);
        assert!(finished.attempts > 0);
    }

    #[test]
    fn a_crash_ends_the_search() {
        // The match handler runs on the supervisor thread: a panic there must stop the workers
        let search =
            Search::start(&ends("A", ""), Until::Found(1000), Device::Cpu { threads: 2 }, |_| panic!("test")).unwrap();
        let shared = Arc::clone(&search.shared);
        assert!(matches!(search.join().ending, Ending::Failed(_)));
        assert!(!shared.keep_alive.load(Ordering::Relaxed));
    }

    fn phrases(phrase_len: usize, max_words: usize) -> Query {
        let config = WordConfig { phrase_len, max_parts: 2, min_word_len: 3, max_words, filter: true, max_targets: 100_000_000 };
        Query::words(Arc::new(words::build(words::BUILT_IN, &config).unwrap()))
    }

    #[test]
    fn word_phrases_need_the_gpu() {
        let search = Search::start(&phrases(6, 100), Until::Found(1), Device::Cpu { threads: 1 }, |_| ());
        assert!(search.err().unwrap().contains("GPU"));
    }

    /// Needs an NVIDIA GPU: cargo test --release -- --ignored
    #[test]
    #[ignore]
    fn gpu_finds_every_kind_of_query_and_is_reusable() {
        let mut gpu = Engine::new(Account::Ed25519, GpuSettings::default(), 1).unwrap();
        let patterns = |list: &[&str], place, look| Query::patterns(list, place, look).unwrap();
        for (q, limit) in [
            (ends("ABCD", ""), 20),
            (ends("", "BCDA"), 20),
            (ends("ABCD", "EA"), 10), // start first, end checked on the CPU
            (ends("AB", "CDEA"), 5),  // end first, start checked on the CPU
            (ends("A", "A"), 10),     // far more hits than one launch can report
            (Query::ends("STAGE", "A", true).unwrap(), 10),
            (patterns(&["ABCD", "WXYZ", "RAND"], START, false), 20),
            (phrases(9, 5000), 20), // the table must go away again for the next one
            (patterns(&["ABCA", "WXYQ"], END, false), 20),
            (patterns(&["ABCDE", "WXYQA"], EITHER, false), 10),
            (patterns(&["ABCDE", "STAGE"], ANYWHERE, true), 20),
            (patterns(&["STAGE", "BLOCK"], START, true), 20),
        ] {
            let (found, finished) = find(&q, Until::Found(limit), Device::Gpu(gpu));
            assert_eq!((found.len(), finished.rejected), (limit, 0), "{q:?}");
            assert_eq!(finished.ending, Ending::Complete);
            gpu = finished.gpu.unwrap();
        }
        let many: Vec<String> = (0..256u32).map(|i| format!("ALG{}{}", (b'A' + (i / 26) as u8) as char, (b'A' + (i % 26) as u8) as char)).collect();
        let q = Query::patterns(&many, START, false).unwrap();
        let (found, finished) = find(&q, Until::EachOnce, Device::Gpu(gpu));
        assert_eq!((found.len(), finished.ending), (256, Ending::Complete));
    }

    /// Needs an NVIDIA GPU: cargo test --release -- --ignored
    #[test]
    #[ignore]
    fn gpu_finds_falcon_accounts() {
        let mut gpu = Engine::new(Account::Falcon, GpuSettings::default(), 1).unwrap();
        let patterns = |list: &[&str], place, look| Query::patterns(list, place, look).unwrap();
        for (q, limit) in [
            (ends("ABC", ""), 20),
            (ends("", "CDA"), 20),
            (ends("AB", "EA"), 20),
            (ends("A", "A"), 20), // several in every launch
            (Query::ends("STAG", "A", true).unwrap(), 10),
            (patterns(&["ABCD", "WXYZ", "RAND"], START, false), 10),
            (phrases(6, 5000), 20), // the table must go away again for the next one
            (phrases(8, 5000), 5),
            (patterns(&["ABA", "WXQ"], END, false), 20),
            (patterns(&["ABCD", "WXQA"], EITHER, false), 10),
            (patterns(&["ABCD", "STAGE"], ANYWHERE, true), 20),
        ] {
            let q = q.of(Account::Falcon);
            let (found, finished) = find(&q, Until::Found(limit), Device::Gpu(gpu));
            let (chance, rate) = (q.targets()[0].1, finished.attempts as f64 / finished.elapsed.as_secs_f64());
            println!("{limit} found in {:.1?}, {rate:.0} addresses/s, 1 in {:.0}", finished.elapsed, 1.0 / chance);
            assert_eq!((found.len(), finished.rejected), (limit, 0));
            assert_eq!(finished.ending, Ending::Complete);
            gpu = finished.gpu.unwrap();
        }
        let q = Query::patterns(&["AB", "CD", "EFG"], START, false).unwrap().of(Account::Falcon);
        let (found, finished) = find(&q, Until::EachOnce, Device::Gpu(gpu));
        assert_eq!((found.len(), finished.rejected), (3, 0));

        // Each kind of account needs its own GPU code
        let search = Search::start(&ends("A", ""), Until::Found(1), Device::Gpu(finished.gpu.unwrap()), |_| ());
        assert!(search.err().unwrap().contains("another kind"));
    }
}
