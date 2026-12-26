//! The GPU search for Falcon-1024 addresses. `falcon.cu` has the GPU code and explains the steps.

use std::{
    collections::HashMap,
    sync::{atomic::Ordering, mpsc, Arc, Mutex},
    thread,
};

use cudarc::{
    driver::{CudaDevice, CudaFunction, CudaSlice, DeviceRepr, LaunchAsync, LaunchConfig},
    nvrtc::Ptx,
};
use rand::{seq::SliceRandom, Rng, RngCore};
use zeroize::Zeroizing;

use crate::{
    check_address, encode_address,
    falcon::{self, Attempt, Counter, CIRCLE, MAX_NORM, ROOTS, SEEDS},
    gpu::{detect, flags, fmt_err, grid_wave, pattern_words, rarity, unpack, MAX_TARGETS, OUT_CAP, TGT_WORDS},
    words::{self, WordTargets},
    AddressMatch, Placement, SearchPlacement, Shared,
};

pub(crate) const PROGRAM: &[u8] = include_bytes!("falcon.ptx.gz");
const KERNELS: [&str; 4] = ["falcon_draw", "falcon_norm", "falcon_public", "falcon_search"];
/// Threads per block, for threads that work alone and for those that share a seed
const THREADS: u32 = 128;
const TEAM: u32 = 64;
/// A launch has this many times the seeds that the GPU works on at once
const WAVES: u32 = 2;
/// Words per seed in the buffer for polynomials, and per address in the list of all of them;
/// both must match the kernels
const POLY_WORDS: usize = 512;
const RECORD: usize = 6;
/// Threads that make sure that the keys of matches are usable. That takes a few hundredths of a
/// second each, and the GPU goes on in the meantime.
const CHECKERS: usize = 3;
/// Addresses per launch on a large card, roughly
pub(crate) const PER_LAUNCH: f64 = 20_000.0;
/// The GPU works out the second length with fewer digits than the CPU, so close to the limit
/// they may disagree on whether a seed passes
const TOLERANCE: f64 = 1e-4;

/// A list of seeds, with its length in front
type List = CudaSlice<u32>;

pub struct FalconGpu {
    dev: Arc<CudaDevice>,
    roots: CudaSlice<u32>,
    circle: CudaSlice<f32>,
    polys: CudaSlice<u32>,
    /// Seeds that passed the first three steps
    drawn: List,
    short: List,
    keys: List,
    /// Patterns, `TGT_WORDS` words each
    tgt: CudaSlice<u64>,
    /// Phrase hash table (word-list mode)
    table: CudaSlice<u64>,
    out: CudaSlice<u64>,
    /// Every address of a launch, `RECORD` words each
    all: CudaSlice<u64>,
    /// Blocks per launch of each kernel
    blocks: [u32; 4],
    words: Option<Phrases>,
}

struct Phrases {
    targets: Arc<WordTargets>,
    /// 2^bits entries in the hash table
    bits: u32,
}

/// What the last kernel compares addresses with
#[derive(Clone, Copy)]
struct Target {
    /// Number of patterns, and their places from bit 16 up
    cfg: u32,
    /// 0 to compare with patterns instead of phrases
    table_bits: u32,
    shift: u32,
}

/// An address that the GPU found
struct Hit {
    entropy: Zeroizing<[u8; 32]>,
    address: String,
    found: Vec<(String, Placement)>,
    /// Word-list mode only: the phrase split into words
    words: Option<String>,
}

fn entropy(prefix: &[u8; 24], id: u32) -> Zeroizing<[u8; 32]> {
    let mut bytes = Zeroizing::new([0; 32]);
    bytes[..24].copy_from_slice(prefix);
    bytes[24..].copy_from_slice(&(id as u64).to_le_bytes());
    bytes
}

/// The seeds, addresses and salts of a launch
fn read_records(records: &[u64]) -> impl Iterator<Item = (u32, [u8; 32], u32)> + '_ {
    records.chunks_exact(RECORD).map(|r| {
        let mut address = [0; 32];
        for (bytes, word) in address.chunks_exact_mut(8).zip(r) {
            bytes.copy_from_slice(&word.to_be_bytes());
        }
        ((r[RECORD - 1] >> 32) as u32, address, r[RECORD - 1] as u32)
    })
}

/// The first attempts at keys for the seeds `0..count` of a launch, including those that are
/// slightly too long, by seed. Uses every CPU thread.
fn attempts_on_cpu(prefix: &[u8; 24], count: u32) -> HashMap<u32, Attempt> {
    let threads = thread::available_parallelism().map_or(4, |t| t.get()) as u32;
    thread::scope(|s| {
        let work = |start: u32| {
            let mut found = Vec::new();
            for first in (start * SEEDS as u32..count).step_by((threads * SEEDS as u32) as usize) {
                let seeds = std::array::from_fn(|i| *falcon::key_seed(&entropy(prefix, first + i as u32)));
                let mut attempts = Vec::new();
                falcon::try_seeds_up_to(&seeds, MAX_NORM * (1.0 + TOLERANCE), &mut attempts);
                found.extend(attempts.into_iter().map(|a| (first + a.index as u32, a)));
            }
            found
        };
        let parts: Vec<_> = (0..threads).map(|t| s.spawn(move || work(t))).collect();
        parts.into_iter().flat_map(|p| p.join().unwrap()).filter(|(id, _)| *id < count).collect()
    })
}

impl FalconGpu {
    pub fn new() -> Result<Self, String> {
        detect()?;
        let dev = CudaDevice::new(0).map_err(fmt_err)?;
        dev.load_ptx(Ptx::from(unpack(PROGRAM)), "falcon", &KERNELS).map_err(fmt_err)?;

        let mut blocks = [0; 4];
        for (blocks, (name, threads)) in blocks.iter_mut().zip(KERNELS.into_iter().zip([THREADS, TEAM, TEAM, THREADS])) {
            *blocks = grid_wave(&dev, "falcon", name, threads)?;
        }
        blocks[0] *= WAVES;
        let seeds = (blocks[0] * THREADS) as usize;

        let polys = dev.alloc_zeros(seeds * POLY_WORDS).map_err(|e| {
            format!("{e:?} (a Falcon search needs {} MB of GPU memory)", (seeds * POLY_WORDS * 4) >> 20)
        })?;
        let list = || dev.alloc_zeros::<u32>(seeds + 1).map_err(fmt_err);
        let circle = CIRCLE.0.iter().zip(&CIRCLE.1).flat_map(|(&c, &s)| [c as f32, s as f32]).collect::<Vec<_>>();
        let mut gpu = FalconGpu {
            roots: dev.htod_copy([ROOTS.0, ROOTS.1].concat()).map_err(fmt_err)?,
            circle: dev.htod_copy(circle).map_err(fmt_err)?,
            polys,
            drawn: list()?,
            short: list()?,
            keys: list()?,
            tgt: dev.alloc_zeros(MAX_TARGETS * TGT_WORDS).map_err(fmt_err)?,
            table: dev.alloc_zeros(1).map_err(fmt_err)?,
            out: dev.alloc_zeros(OUT_CAP + 1).map_err(fmt_err)?,
            all: dev.alloc_zeros(seeds * RECORD).map_err(fmt_err)?,
            blocks,
            words: None,
            dev,
        };
        let n = gpu.selftest(1 << 15)?;
        println!("GPU self-test passed ({n} Falcon-1024 addresses match the CPU implementation)");
        Ok(gpu)
    }

    /// Seeds per launch
    fn seeds(&self) -> u32 {
        self.blocks[0] * THREADS
    }

    /// Upload the phrase hash table and switch to word-list mode
    pub fn set_words(&mut self, targets: Arc<WordTargets>) -> Result<(), String> {
        let (table, bits) = words::build_hash_table(&targets.keys);
        if bits > 31 {
            return Err("too many phrases for the GPU hash table".into());
        }
        let bytes = table.len() * 8;
        self.table = self
            .dev
            .htod_copy(table)
            .map_err(|e| format!("{e:?} (the phrase table needs {} MB of GPU memory)", bytes >> 20))?;
        self.words = Some(Phrases { targets, bits });
        Ok(())
    }

    /// Leave word-list mode and free the phrase table
    pub fn clear_words(&mut self) {
        if self.words.take().is_some() {
            if let Ok(empty) = self.dev.alloc_zeros(1) {
                self.table = empty;
            }
        }
    }

    fn upload(&mut self, targets: &[String], lookalikes: bool) -> Result<(), String> {
        let words: Vec<u64> = targets.iter().flat_map(|t| pattern_words(t, lookalikes)).collect();
        self.dev.htod_sync_copy_into(&words, &mut self.tgt.slice_mut(..words.len())).map_err(fmt_err)
    }

    /// Try all seeds that start with these bytes. Returns the number of addresses, and the places
    /// of those that match in the list of all.
    fn launch(&mut self, prefix: &[u8; 24], target: Target) -> Result<(usize, Vec<usize>), String> {
        let p = |i: usize| u64::from_le_bytes(prefix[i * 8..i * 8 + 8].try_into().expect("8 bytes"));
        for list in [&mut self.drawn, &mut self.short, &mut self.keys] {
            self.dev.memset_zeros(list).map_err(fmt_err)?;
        }
        self.dev.memset_zeros(&mut self.out).map_err(fmt_err)?;

        let kernel = |i: usize, threads: u32| -> Result<(CudaFunction, LaunchConfig), String> {
            let f = self.dev.get_func("falcon", KERNELS[i]).ok_or_else(|| format!("kernel {} missing", KERNELS[i]))?;
            Ok((f, LaunchConfig { grid_dim: (self.blocks[i], 1, 1), block_dim: (threads, 1, 1), shared_mem_bytes: 0 }))
        };
        // Sound: the arguments are those of the kernels, and every buffer has room for all seeds
        unsafe {
            let (f, size) = kernel(0, THREADS)?;
            f.launch(size, (p(0), p(1), p(2), &mut self.polys, &mut self.drawn)).map_err(fmt_err)?;
            let (f, size) = kernel(1, TEAM)?;
            f.launch(size, (&self.polys, &self.circle, &self.drawn, &mut self.short)).map_err(fmt_err)?;
            let (f, size) = kernel(2, TEAM)?;
            f.launch(size, (&mut self.polys, &self.roots, &self.short, &mut self.keys)).map_err(fmt_err)?;
            let (f, size) = kernel(3, THREADS)?;
            let Target { cfg, table_bits, shift } = target;
            f.launch(
                size,
                (&self.polys, &self.keys, &self.tgt, cfg, &self.table, table_bits, shift, &mut self.out, &mut self.all),
            )
            .map_err(fmt_err)?;
        }
        let out = self.dev.dtoh_sync_copy(&self.out).map_err(fmt_err)?;
        let hits = out[1..=(out[0] as usize).min(OUT_CAP)].iter().map(|&k| k as usize).collect();
        Ok((self.read(&self.keys, 1)?[0] as usize, hits))
    }

    /// The first numbers of a buffer
    fn read<T: DeviceRepr>(&self, from: &CudaSlice<T>, n: usize) -> Result<Vec<T>, String> {
        self.dev.dtoh_sync_copy(&from.slice(..n)).map_err(fmt_err)
    }

    /// Compare a launch with the CPU: whether the seeds `0..count` pass, their addresses, and
    /// which addresses of the whole launch match some patterns. Returns the number of addresses.
    fn selftest(&mut self, count: u32) -> Result<usize, String> {
        let mut rng = rand::thread_rng();
        let count = count.min(self.seeds());
        let mut prefix = [0; 24];
        rng.fill_bytes(&mut prefix);
        // Short patterns, to get many matches
        let targets: Vec<String> = ["A", "Q4", "TE", "MOO", "S"].choose_multiple(&mut rng, 3).map(|t| t.to_string()).collect();
        let place = rng.gen_range(1..8);
        let placement = SearchPlacement { start: place & 1 != 0, anywhere: place & 2 != 0, end: place & 4 != 0 };
        let lookalikes = rng.gen();
        self.upload(&targets, lookalikes)?;
        let target = Target { cfg: flags(&targets, &placement, lookalikes), table_bits: 0, shift: 0 };
        let (n, hits) = self.launch(&prefix, target)?;
        let records: Vec<_> = read_records(&self.read(&self.all, n * RECORD)?).collect();

        let mut expected = attempts_on_cpu(&prefix, count);
        let mut compared = 0;
        for (id, address, salt) in records.iter().filter(|r| r.0 < count) {
            let attempt = expected.remove(id).ok_or("GPU self-test FAILED: a seed should not have passed")?;
            let (right, right_salt) = falcon::address_bytes(&attempt.key).ok_or("no salt")?;
            if (*address, *salt) != (right, right_salt as u32) {
                return Err("GPU self-test FAILED: a Falcon address differs from the CPU".into());
            }
            compared += 1;
        }
        if expected.values().any(|a| a.norm < MAX_NORM * (1.0 - TOLERANCE)) {
            return Err("GPU self-test FAILED: a seed should have passed".into());
        }

        let matches = |k: usize| check_address(&encode_address(&records[k].1), &targets, &placement, lookalikes).is_some();
        let right = (0..n).filter(|&k| matches(k)).count();
        if hits.len() != right.min(OUT_CAP) || !hits.iter().all(|&k| matches(k)) {
            return Err("GPU self-test FAILED: pattern matching differs from the CPU".into());
        }
        Ok(compared)
    }

    /// Compare several whole launches with the CPU. Returns the number of addresses.
    pub fn check(&mut self) -> Result<usize, String> {
        self.clear_words();
        (0..6).map(|_| self.selftest(u32::MAX)).sum()
    }

    pub fn run(
        &mut self,
        shared: &Shared,
        tx: mpsc::Sender<AddressMatch>,
        placement: &SearchPlacement,
    ) -> Result<(), String> {
        let (hits_tx, hits_rx) = mpsc::sync_channel::<Vec<Hit>>(CHECKERS);
        let hits_rx = Mutex::new(hits_rx);
        thread::scope(|s| {
            for _ in 0..CHECKERS {
                let (tx, hits_rx) = (tx.clone(), &hits_rx);
                s.spawn(move || loop {
                    let next = match hits_rx.lock() {
                        Ok(rx) => rx.recv(),
                        Err(_) => return,
                    };
                    let Ok(hits) = next else { return };
                    if !report(shared, &tx, hits) {
                        return shared.keep_alive.store(false, Ordering::Relaxed);
                    }
                });
            }
            // Takes the only sender along, so the other threads end when it does
            self.search(shared, hits_tx, placement)
        })
    }

    fn search(&mut self, shared: &Shared, tx: mpsc::SyncSender<Vec<Hit>>, placement: &SearchPlacement) -> Result<(), String> {
        let mut rng = rand::thread_rng();
        let mut counter = Counter::default();
        let phrases = self.words.as_ref().map(|w| (Arc::clone(&w.targets), w.bits));
        // Patterns now on the GPU. They change only when --once removes one.
        let mut uploaded: Vec<String> = Vec::new();

        while shared.keep_alive.load(Ordering::Relaxed) {
            let target = match &phrases {
                Some((targets, bits)) => {
                    Target { cfg: 0, table_bits: *bits, shift: 64 - 5 * targets.key_chars as u32 }
                }
                None => {
                    let targets = match shared.targets.read() {
                        Ok(t) => t.clone(),
                        Err(_) => return Ok(()),
                    };
                    if targets.is_empty() {
                        return Ok(());
                    }
                    if uploaded != targets {
                        self.upload(&targets, shared.lookalikes)?;
                        uploaded = targets;
                    }
                    Target { cfg: flags(&uploaded, placement, shared.lookalikes), table_bits: 0, shift: 0 }
                }
            };

            let mut prefix = Zeroizing::new([0u8; 24]);
            rng.fill_bytes(&mut *prefix);
            let (n, places) = self.launch(&prefix, target)?;
            shared.attempts.fetch_add(counter.add(n), Ordering::Relaxed);
            if places.is_empty() {
                continue;
            }

            let records: Vec<_> = read_records(&self.read(&self.all, n * RECORD)?).collect();
            let mut hits = Vec::new();
            for k in places {
                let (id, bytes, _) = records[k];
                let (entropy, address) = (entropy(&prefix, id), encode_address(&bytes));
                let hit = |found, words| Hit { entropy, address: address.clone(), found, words };
                match &phrases {
                    Some((targets, _)) => {
                        // The table holds only the first letters of long phrases
                        let phrase = &address[..targets.phrase_len];
                        if let Some(parts) = targets.segment(phrase) {
                            hits.push(hit(vec![(phrase.to_string(), Placement::Start)], Some(parts.join(" "))));
                        }
                    }
                    None => match check_address(&address, &uploaded, placement, shared.lookalikes) {
                        Some(found) if shared.accepts(&address) => hits.push(hit(found, None)),
                        Some(_) => {}
                        None => _ = shared.rejected.fetch_add(1, Ordering::Relaxed),
                    },
                }
            }
            if !hits.is_empty() && tx.send(hits).is_err() {
                return Ok(());
            }
        }
        Ok(())
    }
}

/// Pass on one of the addresses from a launch: of those with a usable key, the one with the rarest
/// match. All seeds of a launch share 24 of their 32 bytes, so whoever has one recovery phrase
/// can work out the others. Returns false if nobody is listening any more.
fn report(shared: &Shared, tx: &mpsc::Sender<AddressMatch>, mut hits: Vec<Hit>) -> bool {
    let score = |h: &Hit| h.found.iter().map(|(t, _)| rarity(t, shared.lookalikes)).max().unwrap_or(0);
    hits.sort_by_key(|h| std::cmp::Reverse(score(h)));
    for hit in hits {
        if falcon::address(&hit.entropy).as_ref() == Some(&hit.address) {
            return shared.report(tx, &hit.address, &hit.entropy, hit.found, hit.words);
        }
        if !is_first_attempt(&hit) {
            shared.rejected.fetch_add(1, Ordering::Relaxed);
        }
    }
    true
}

/// Was the GPU right about an address whose key can't be used? Falcon goes on to another key for
/// these seeds, which happens to about 1 in 11.
fn is_first_attempt(hit: &Hit) -> bool {
    let mut attempts = Vec::new();
    falcon::try_seeds_up_to(&[*falcon::key_seed(&hit.entropy); SEEDS], MAX_NORM * (1.0 + TOLERANCE), &mut attempts);
    let address = |a: &Attempt| falcon::address_bytes(&a.key).map(|(bytes, _)| encode_address(&bytes));
    attempts.first().and_then(address).as_ref() == Some(&hit.address)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs an NVIDIA GPU: cargo test --release -- --ignored
    #[test]
    #[ignore]
    fn falcon_on_the_gpu_agrees_with_the_cpu() {
        let mut gpu = FalconGpu::new().unwrap();
        let n = gpu.check().unwrap();
        println!("{n} addresses from {} seeds per launch", gpu.seeds());
        assert!(n > 10_000, "{n}");
    }
}
