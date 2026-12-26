use std::{
    io::Read,
    sync::{atomic::Ordering, mpsc, Arc},
};

use cudarc::{
    driver::{result, sys::CUdevice_attribute, CudaDevice, CudaSlice, LaunchAsync, LaunchConfig},
    nvrtc::Ptx,
};
use ed25519_dalek::SigningKey;
use flate2::read::GzDecoder;
use num_bigint::BigUint;
use rand::RngCore;
use serde::Serialize;
use sha2::{Digest, Sha512_256};
use zeroize::Zeroizing;

use crate::{
    check_address, encode_address, falcon_gpu, lookalike, Account, AddressMatch, Placement, SearchPlacement, Shared,
};
use crate::words::{self, WordTargets};

/// Blocks per search launch, roughly: the grid is rounded to whole waves of what the GPU
/// runs at once, so that no SM sits idle while a last partial wave finishes
pub const TARGET_BLOCKS: u32 = 2048;
const THREADS: u32 = 128;
/// Most patterns a GPU search can look for at once
pub const MAX_TARGETS: usize = 256;
pub(crate) const TGT_WORDS: usize = 16; // words per pattern in the search kernel's table; must match the kernel

/// How a search is spread over the GPU. The best values differ from card to card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuSettings {
    /// Keys per thread per launch
    pub iters: u32,
    /// Keys sharing one field inversion (1-64)
    pub batch: u32,
    /// Window size of the lookup table, in bits (2-16)
    pub window: u32,
}

impl Default for GpuSettings {
    /// The fastest on an RTX 5090
    fn default() -> Self {
        GpuSettings { iters: 64, batch: 64, window: 16 }
    }
}

/// Settings tried by --tune
pub const TUNE_WINDOWS: &[u32] = &[8, 11, 13, 15, 16];
pub const TUNE_BATCHES: &[u32] = &[16, 32, 64];
pub const TUNE_ITERS: &[u32] = &[16, 64, 128];
pub(crate) const OUT_CAP: usize = 1024; // must match MAXR in the kernel
const ESZ: usize = 24; // ints per lookup-table entry; must match ESZ in the kernel

/// Would phrases turn up so often that a launch can't report them all? `keys` counts the
/// different phrase starts of `key_chars` letters.
pub fn too_many_hits(account: Account, keys: f64, key_chars: usize, iters: u32) -> bool {
    let per_launch = match account {
        // Roughly, as the grid is rounded to whole waves
        Account::Ed25519 => TARGET_BLOCKS as f64 * THREADS as f64 * iters as f64,
        Account::Falcon => falcon_gpu::PER_LAUNCH,
    };
    keys / 32f64.powi(key_chars as i32) * per_launch > 200.0
}

pub(crate) fn fmt_err<E: std::fmt::Debug>(e: E) -> String {
    format!("{e:?}")
}

/// Value of a base32 character (A-Z = 0-25, 2-7 = 26-31)
fn base32_value(c: u8) -> u64 {
    match c {
        b'A'..=b'Z' => (c - b'A') as u64,
        _ => (c - b'2') as u64 + 26,
    }
}

/// A pattern as the search kernel compares it: its length, then for each 12 characters
/// three words with 5 bits per character from the top: the characters, the same with each
/// look-alike digit swapped in (only if `lookalikes`), and the mask of the characters used.
pub(crate) fn pattern_words(target: &str, lookalikes: bool) -> [u64; TGT_WORDS] {
    let mut w = [0u64; TGT_WORDS];
    w[0] = target.len() as u64;
    for (c, chunk) in target.as_bytes().chunks(12).enumerate() {
        for (j, &ch) in chunk.iter().enumerate() {
            let shift = 59 - 5 * j;
            let alt = if lookalikes { lookalike(ch).unwrap_or(ch) } else { ch };
            w[1 + 3 * c] |= base32_value(ch) << shift;
            w[2 + 3 * c] |= base32_value(alt) << shift;
            w[3 + 3 * c] |= 31 << shift;
        }
    }
    w
}

/// The number of patterns, and from bit 16 up where they may be, as the kernels take it
pub(crate) fn flags(targets: &[String], placement: &SearchPlacement, lookalikes: bool) -> u32 {
    let SearchPlacement { start, anywhere, end } = *placement;
    let flags = start as u32 | (anywhere as u32) << 1 | (end as u32) << 2 | (lookalikes as u32) << 3;
    targets.len() as u32 | flags << 16
}

/// Hash-table keys for every look-alike spelling of the patterns, and the number of leading
/// characters they cover: as many as the shortest pattern has, up to 12. The CPU checks the rest.
fn spelling_keys(targets: &[String]) -> (Vec<u64>, usize) {
    let shortest = targets.iter().map(|t| t.len()).min().unwrap_or(1);
    let chars = shortest.min(words::MAX_KEY_CHARS);
    let mut all = Vec::new();
    for t in targets {
        let mut keys = vec![0u64];
        for c in t.bytes().take(chars) {
            keys = std::iter::once(c)
                .chain(lookalike(c))
                .flat_map(|c| keys.iter().map(move |k| (k << 5) | base32_value(c)))
                .collect();
        }
        all.extend(keys);
    }
    all.sort_unstable();
    all.dedup();
    (all, chars)
}

/// How rare a match for this pattern is, in bits (searching at the same place)
pub(crate) fn rarity(target: &str, lookalikes: bool) -> usize {
    let doubled = if lookalikes { target.bytes().filter(|&c| lookalike(c).is_some()).count() } else { 0 };
    5 * target.len() - doubled
}

/// A key whose address matched, with every pattern it matched
struct Hit {
    seed: Zeroizing<[u8; 32]>,
    addr: String,
    found: Vec<(String, Placement)>,
}

/// All keys of one launch share 24 of their 32 seed bytes, so whoever has one recovery phrase
/// can work out the others. Keep a single key: the one with the rarest match, so that a short
/// pattern can not push out a long one.
fn keep_rarest(hits: &mut Vec<Hit>, lookalikes: bool) {
    let score = |h: &Hit| h.found.iter().map(|(t, _)| rarity(t, lookalikes)).max().unwrap_or(0);
    let best = hits.iter().enumerate().max_by_key(|(_, h)| score(h)).map(|(i, _)| i);
    if let Some(i) = best {
        hits.swap(0, i);
        hits.truncate(1);
    }
}

/// Public keys from ed25519-dalek, using every CPU thread
fn cpu_public_keys(seeds: &[[u8; 32]]) -> Vec<[u8; 32]> {
    let threads = std::thread::available_parallelism().map_or(4, |t| t.get());
    let chunk = seeds.len().div_ceil(threads).max(1);
    std::thread::scope(|s| {
        let parts: Vec<_> = seeds
            .chunks(chunk)
            .map(|c| s.spawn(move || c.iter().map(|seed| SigningKey::from_bytes(seed).verifying_key().to_bytes()).collect::<Vec<_>>()))
            .collect();
        parts.into_iter().flat_map(|h| h.join().unwrap()).collect()
    })
}

/// Base point x, y and 2*d, as 32 little-endian bytes each
fn curve_consts() -> [u8; 96] {
    let one = BigUint::from(1u8);
    let p = (&one << 255u32) - 19u32;
    let bx = BigUint::parse_bytes(
        b"15112221349535400772501151409588531511454012693041857206046113283949847762202",
        10,
    )
    .unwrap();
    let by = BigUint::parse_bytes(
        b"46316835694926478169428394003475163141307993866256225615783033603165251855960",
        10,
    )
    .unwrap();
    let inv = |a: &BigUint| a.modpow(&(&p - 2u32), &p);
    let d = ((&p - BigUint::from(121665u32)) * inv(&BigUint::from(121666u32))) % &p;

    // Sanity check: -x^2 + y^2 == 1 + d x^2 y^2 (mod p)
    let x2 = (&bx * &bx) % &p;
    let y2 = (&by * &by) % &p;
    let lhs = (&p - &x2 + &y2) % &p;
    let rhs = (&one + (((&d * &x2) % &p) * &y2) % &p) % &p;
    assert_eq!(lhs, rhs, "base point constants are not on the curve");

    let d2 = (&d * 2u32) % &p;
    let mut out = [0u8; 96];
    for (i, v) in [bx, by, d2].iter().enumerate() {
        let b = v.to_bytes_le();
        out[i * 32..i * 32 + b.len()].copy_from_slice(&b);
    }
    out
}

/// The GPU code in `kernel.cu`, compiled by `build.rs`. It runs on every card from
/// `MIN_CAPABILITY` up: the driver translates it for the card it finds.
const KERNEL: &[u8] = include_bytes!("kernel.ptx.gz");
/// Compute capability of the RTX 30 series
const MIN_CAPABILITY: i32 = 8;
/// Numbers in the compiled code that stand for `batch`, the window size and the number of
/// windows; must match the kernel
const SETTINGS: [&str; 3] = [", 1000000001;", ", 1000000002;", ", 1000000003;"];

/// Windows of `wbits` bits for a scalar below 2^255. They must cover 256 bits: the scalar's bit
/// 254 is always set, so a top window of a full `wbits` bits would hold a digit above the
/// table's largest entry.
fn windows(wbits: u32) -> u32 {
    256u32.div_ceil(wbits)
}

/// GPU code that is built into the program
pub(crate) fn unpack(program: &[u8]) -> String {
    let mut code = String::new();
    GzDecoder::new(program).read_to_string(&mut code).expect("the built-in GPU code is intact");
    code
}

/// The GPU code for these settings
fn kernel(batch: u32, wbits: u32) -> String {
    let mut code = unpack(KERNEL);
    for (number, value) in SETTINGS.iter().zip([batch, wbits, windows(wbits)]) {
        code = code.replace(number, &format!(", {value};"));
    }
    code
}

/// Phrase hash table on the device (word-list mode)
struct WordGpu {
    ht: CudaSlice<u64>,
    ht_bits: u32,
    /// 64 - 5 * (number of leading characters used as the key)
    shift: u32,
    targets: Arc<WordTargets>,
}

pub struct Gpu {
    dev: Arc<CudaDevice>,
    table: CudaSlice<i32>,
    /// Patterns for the search kernel, `TGT_WORDS` words each
    tgt: CudaSlice<u64>,
    /// (mask, value) pairs for the prefix search
    pairs: CudaSlice<u64>,
    out: CudaSlice<u64>,
    iters: u32,
    batch: u32,
    wbits: u32,
    words: Option<WordGpu>,
    /// Blocks per launch of each search kernel (see `TARGET_BLOCKS`)
    grids: [(&'static str, u32); 3],
}

/// A GPU that searches can use
#[derive(Serialize, Clone, Debug)]
pub struct GpuInfo {
    pub name: String,
    /// Addresses per second to expect, very roughly
    pub rate: f64,
}

/// Addresses per second to expect from a card with this many processors, compared with an RTX 5090.
/// NVIDIA lists the same number of integer multiplications per processor and clock cycle for every
/// card since the RTX 30 series (CUDA Best Practices Guide, table 5).
fn expected_rate(processors: i32, clock_khz: i32) -> f64 {
    690e6 * (processors as f64 / 170.0) * (clock_khz as f64 / 2_407_000.0)
}

/// The GPU a search would use, or why there is none
pub fn detect() -> Result<GpuInfo, String> {
    // Without this check, using a missing library is a panic. Sound: this is NVIDIA's own
    // library, which cudarc is about to load anyway.
    #[cfg(windows)]
    unsafe { libloading::Library::new("nvcuda.dll") }.map_err(|_| "No NVIDIA graphics driver was found.")?;
    let find = || {
        result::init()?;
        let device = result::device::get(0)?;
        // Sound: the device comes from `get`
        let read = |attribute| unsafe { result::device::get_attribute(device, attribute) };
        let capability = read(CUdevice_attribute::CU_DEVICE_ATTRIBUTE_COMPUTE_CAPABILITY_MAJOR)?;
        let processors = read(CUdevice_attribute::CU_DEVICE_ATTRIBUTE_MULTIPROCESSOR_COUNT)?;
        let clock = read(CUdevice_attribute::CU_DEVICE_ATTRIBUTE_CLOCK_RATE)?;
        Ok((GpuInfo { name: result::device::get_name(device)?, rate: expected_rate(processors, clock) }, capability))
    };
    let (gpu, capability) = find().map_err(|e: result::DriverError| format!("No usable NVIDIA GPU was found ({e:?})."))?;
    if capability < MIN_CAPABILITY {
        return Err(format!("The {} is too old: GPU searches need an RTX 30 series card or newer.", gpu.name));
    }
    Ok(gpu)
}

/// Blocks of a kernel that the GPU runs at once
pub(crate) fn grid_wave(dev: &Arc<CudaDevice>, module: &str, name: &str, threads: u32) -> Result<u32, String> {
    let sms = dev
        .attribute(CUdevice_attribute::CU_DEVICE_ATTRIBUTE_MULTIPROCESSOR_COUNT)
        .map_err(fmt_err)?
        .max(1) as u32;
    let f = dev.get_func(module, name).ok_or_else(|| format!("kernel {name} missing"))?;
    let per_sm = f.occupancy_max_active_blocks_per_multiprocessor(threads, 0, None).map_err(fmt_err)?.max(1);
    Ok(sms * per_sm)
}

/// Blocks per launch for a search kernel: whole waves of resident blocks, about TARGET_BLOCKS
fn grid_size(dev: &Arc<CudaDevice>, name: &str) -> Result<u32, String> {
    let wave = grid_wave(dev, "vanity", name, THREADS)?;
    let waves = (TARGET_BLOCKS as f64 / wave as f64).round().max(1.0) as u32;
    Ok(wave * waves)
}

impl Gpu {
    pub fn new(settings: GpuSettings, n_targets: usize) -> Result<Self, String> {
        let GpuSettings { iters, batch, window: wbits } = settings;
        if n_targets > MAX_TARGETS {
            return Err(format!("GPU mode supports at most {MAX_TARGETS} patterns"));
        }
        if iters == 0 {
            return Err("--gpu-iters must be at least 1".into());
        }
        if !(1..=64).contains(&batch) {
            return Err("--gpu-batch must be between 1 and 64".into());
        }
        if !(2..=16).contains(&wbits) {
            return Err("--gpu-window must be between 2 and 16".into());
        }
        // Signed-digit table: NWIN windows x (2^(w-1) + 1) entries x ESZ ints
        let nwin = windows(wbits) as usize;
        let table_len = nwin * ((1usize << (wbits - 1)) + 1) * ESZ;
        // Each thread works through its keys in groups of `batch`
        let iters = iters.div_ceil(batch) * batch;

        detect()?;
        let dev = CudaDevice::new(0).map_err(fmt_err)?;
        dev.load_ptx(Ptx::from(kernel(batch, wbits)), "vanity", &["build_table", "search", "selftest", "search_words", "search_prefix", "selftest_prefix", "fe_test", "match_test"])
            .map_err(fmt_err)?;

        // Build the fixed-base lookup table on the device
        let consts = dev.htod_copy(curve_consts().to_vec()).map_err(fmt_err)?;
        let mut table = dev.alloc_zeros::<i32>(table_len).map_err(fmt_err)?;
        let f = dev.get_func("vanity", "build_table").ok_or("kernel build_table missing")?;
        let cfg = LaunchConfig { grid_dim: (((table_len / ESZ) as u32).div_ceil(THREADS), 1, 1), block_dim: (THREADS, 1, 1), shared_mem_bytes: 0 };
        unsafe { f.launch(cfg, (&mut table, &consts)) }.map_err(fmt_err)?;
        dev.synchronize().map_err(fmt_err)?;

        let tgt = dev.alloc_zeros::<u64>(MAX_TARGETS * TGT_WORDS).map_err(fmt_err)?;
        let pairs = dev.alloc_zeros::<u64>(MAX_TARGETS * 2).map_err(fmt_err)?;
        let out = dev.alloc_zeros::<u64>(OUT_CAP + 1).map_err(fmt_err)?;

        let mut grids = [("search", 0), ("search_prefix", 0), ("search_words", 0)];
        for g in grids.iter_mut() {
            g.1 = grid_size(&dev, g.0)?;
        }
        let gpu = Gpu { dev, table, tgt, pairs, out, iters, batch, wbits, words: None, grids };
        gpu.selftest()?;
        Ok(gpu)
    }

    /// Compare GPU public keys and addresses against the CPU implementation, at startup
    fn selftest(&self) -> Result<(), String> {
        let n = self.selftest_n(256, 4096)?;
        println!(
            "GPU self-test passed ({n} keys match the CPU implementation, batch size {}, window {} bits)",
            self.batch, self.wbits
        );
        Ok(())
    }

    /// Derive `n_full` random keys through the full path (public key and address) and
    /// `n_fast` through the prefix-only path, and compare all of them with ed25519-dalek.
    /// Returns the number of keys checked.
    pub fn selftest_n(&self, n_full: usize, n_fast: usize) -> Result<usize, String> {
        let mut seeds = vec![[0u8; 32]; n_full];
        seeds.iter_mut().for_each(|s| rand::thread_rng().fill_bytes(s));
        let flat: Vec<u8> = seeds.concat();

        let d_seeds = self.dev.htod_copy(flat).map_err(fmt_err)?;
        let mut d_out = self.dev.alloc_zeros::<u8>(n_full * 90).map_err(fmt_err)?;
        let f = self.dev.get_func("vanity", "selftest").ok_or("kernel selftest missing")?;
        // Each GPU thread handles `batch` seeds, so the batch-inversion path is what gets tested
        let blocks = (n_full as u32).div_ceil(self.batch).div_ceil(THREADS);
        let cfg = LaunchConfig { grid_dim: (blocks, 1, 1), block_dim: (THREADS, 1, 1), shared_mem_bytes: 0 };
        unsafe { f.launch(cfg, (&self.table, &d_seeds, &mut d_out, n_full as u32)) }.map_err(fmt_err)?;
        let out = self.dev.dtoh_sync_copy(&d_out).map_err(fmt_err)?;
        for (i, pk) in cpu_public_keys(&seeds).iter().enumerate() {
            let rec = &out[i * 90..i * 90 + 90];
            if rec[..32] != *pk {
                return Err("GPU self-test FAILED: public key differs from CPU".into());
            }
            if rec[32..] != *encode_address(pk).as_bytes() {
                return Err("GPU self-test FAILED: address/checksum differs from CPU".into());
            }
        }

        // The prefix-only path used by start-of-address, look-alike and word-list searches
        let mut prefix = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut prefix);
        let p = |i: usize| u64::from_le_bytes(prefix[i * 8..i * 8 + 8].try_into().unwrap());
        let base = p(3) >> 1;
        let blocks = (n_fast as u32).div_ceil(self.batch).div_ceil(THREADS);
        let n_fast = (blocks * THREADS * self.batch) as usize;
        let mut d_keys = self.dev.alloc_zeros::<u64>(n_fast).map_err(fmt_err)?;
        let f = self.dev.get_func("vanity", "selftest_prefix").ok_or("kernel selftest_prefix missing")?;
        let cfg = LaunchConfig { grid_dim: (blocks, 1, 1), block_dim: (THREADS, 1, 1), shared_mem_bytes: 0 };
        unsafe { f.launch(cfg, (&self.table, p(0), p(1), p(2), base, &mut d_keys)) }.map_err(fmt_err)?;
        let keys = self.dev.dtoh_sync_copy(&d_keys).map_err(fmt_err)?;
        let fast_seeds: Vec<[u8; 32]> = (0..n_fast)
            .map(|i| {
                let mut seed = prefix;
                seed[24..].copy_from_slice(&(base + i as u64).to_le_bytes());
                seed
            })
            .collect();
        for (pk, key) in cpu_public_keys(&fast_seeds).iter().zip(&keys) {
            if pk[..8] != key.to_be_bytes() {
                return Err("GPU self-test FAILED: key prefix differs from CPU".into());
            }
        }
        Ok(n_full + n_fast)
    }

    /// Compare the GPU's field arithmetic (multiply, square, add, subtract, reduce, invert)
    /// with exact big-number results, on edge values and random numbers. Returns the number
    /// of pairs checked.
    pub fn check_field(&self) -> Result<usize, String> {
        let one = BigUint::from(1u8);
        let p = (&one << 255u32) - 19u32;
        let m = &one << 256u32;
        let hex = |s: &str| BigUint::parse_bytes(s.repeat(8).as_bytes(), 16).unwrap();
        let mut edge: Vec<BigUint> = [0u32, 1, 2, 19, 37, 38, 39].iter().map(|&v| BigUint::from(v)).collect();
        for d in [1u32, 2, 19, 20, 37, 38, 39] {
            edge.push(&m - d);
        }
        for v in [&p - 1u32, p.clone(), &p + 1u32, &p * 2u32 - 1u32, &p * 2u32, &p - 38u32] {
            edge.push(v);
        }
        for bits in [32u32, 64, 224, 255] {
            edge.push((&one << bits) - 1u32);
            edge.push(&one << bits);
        }
        edge.push((&one << 255u32) + 18u32);
        edge.push((&one << 255u32) + 19u32);
        edge.push(BigUint::from(38u32) << 224u32);
        for s in ["aaaaaaaa", "55555555", "80000000", "ffffffff"] {
            edge.push(hex(s));
        }
        edge.push(&m - 1u32 - (BigUint::from(u32::MAX) << 224u32)); // top limb zero, rest ones
        edge.push(&m - (&one << 32u32)); // lowest limb zero, rest ones

        let mut rng = rand::thread_rng();
        let mut random = || {
            let mut b = [0u8; 32];
            rng.fill_bytes(&mut b);
            let v = BigUint::from_bytes_le(&b);
            // A quarter of the values are just below 2^256, where carries are most likely
            if b[0] & 3 == 0 { &m - 1u32 - (v >> (b[1] as u32 % 255)) } else { v }
        };
        let mut pairs: Vec<(BigUint, BigUint)> = Vec::new();
        for a in &edge {
            for b in &edge {
                pairs.push((a.clone(), b.clone()));
            }
        }
        for _ in 0..1 << 17 {
            pairs.push((random(), random()));
        }

        let limbs = |v: &BigUint| {
            let mut d = v.to_u32_digits();
            d.resize(8, 0);
            d
        };
        let input: Vec<u32> = pairs.iter().flat_map(|(a, b)| [limbs(a), limbs(b)].concat()).collect();
        let n = pairs.len();
        let d_in = self.dev.htod_copy(input).map_err(fmt_err)?;
        let mut d_out = self.dev.alloc_zeros::<u32>(n * 48).map_err(fmt_err)?;
        let f = self.dev.get_func("vanity", "fe_test").ok_or("kernel fe_test missing")?;
        let cfg = LaunchConfig { grid_dim: ((n as u32).div_ceil(THREADS), 1, 1), block_dim: (THREADS, 1, 1), shared_mem_bytes: 0 };
        unsafe { f.launch(cfg, (&d_in, &mut d_out, n as u32)) }.map_err(fmt_err)?;
        let out = self.dev.dtoh_sync_copy(&d_out).map_err(fmt_err)?;

        const NAMES: [&str; 6] = ["multiply", "square", "add", "subtract", "reduce", "invert"];
        for (i, (a, b)) in pairs.iter().enumerate() {
            let r: Vec<BigUint> = (0..6).map(|k| BigUint::from_slice(&out[48 * i + 8 * k..48 * i + 8 * k + 8])).collect();
            let a_p = a % &p;
            let ok = [
                &r[0] % &p == (a * b) % &p,
                &r[1] % &p == (a * a) % &p,
                &r[2] % &p == (a + b) % &p,
                &r[3] % &p == (a + &p * 2u32 - b % &p) % &p,
                r[4] == a_p,
                if a_p == BigUint::from(0u8) { &r[5] % &p == a_p } else { (&r[5] * a) % &p == one },
            ];
            if let Some(k) = ok.iter().position(|&x| !x) {
                return Err(format!("field check FAILED: {} is wrong for a = {a:x}, b = {b:x}", NAMES[k]));
            }
        }
        Ok(n)
    }

    /// Compare the search kernel's pattern matching with `check_address`, for `n` real
    /// addresses and patterns cut from them at random places and lengths (1 to 58), some
    /// changed in one character, some spelled with letters where the address has their
    /// look-alike digits, at every placement. Returns the number of matches among them.
    pub fn check_matcher(&self, n: usize) -> Result<usize, String> {
        const B32: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
        let mut rng = rand::thread_rng();
        let mut seeds = vec![[0u8; 32]; n];
        seeds.iter_mut().for_each(|s| rng.fill_bytes(s));
        let pks = cpu_public_keys(&seeds);

        let (mut addrs, mut tgt, mut flags, mut cases) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for pk in &pks {
            let addr = encode_address(pk);
            let checksum = &Sha512_256::digest(pk)[28..];
            for w in pk.chunks(8) {
                addrs.push(u64::from_be_bytes(w.try_into().unwrap()));
            }
            addrs.extend([(u32::from_be_bytes(checksum.try_into().unwrap()) as u64) << 32, 0]);

            let r = rng.next_u64();
            let s = (r % 58) as usize;
            let len = 1 + (r >> 8) as usize % (58 - s);
            let lookalikes = r >> 20 & 1 == 1;
            let mut pattern: Vec<u8> = addr.as_bytes()[s..s + len].to_vec();
            if r >> 21 & 1 == 1 {
                let i = (r >> 24) as usize % len;
                pattern[i] = B32[(r >> 32) as usize % 32];
            }
            if r >> 22 & 1 == 1 {
                for c in pattern.iter_mut() {
                    if let Some(letter) = (b'A'..=b'Z').find(|&l| lookalike(l) == Some(*c)) {
                        *c = letter;
                    }
                }
            }
            let pattern = String::from_utf8(pattern).unwrap();
            let place = 1 + (r >> 40) as u32 % 7;
            let placement = SearchPlacement { start: place & 1 != 0, anywhere: place & 2 != 0, end: place & 4 != 0 };
            tgt.extend(pattern_words(&pattern, lookalikes));
            flags.push(place | (lookalikes as u32) << 3);
            cases.push((check_address(&addr, &[pattern.clone()], &placement, lookalikes).is_some(), addr, pattern, placement, lookalikes));
        }

        let d_addrs = self.dev.htod_copy(addrs).map_err(fmt_err)?;
        let d_tgt = self.dev.htod_copy(tgt).map_err(fmt_err)?;
        let d_flags = self.dev.htod_copy(flags).map_err(fmt_err)?;
        let mut d_out = self.dev.alloc_zeros::<u8>(n).map_err(fmt_err)?;
        let f = self.dev.get_func("vanity", "match_test").ok_or("kernel match_test missing")?;
        let cfg = LaunchConfig { grid_dim: ((n as u32).div_ceil(THREADS), 1, 1), block_dim: (THREADS, 1, 1), shared_mem_bytes: 0 };
        unsafe { f.launch(cfg, (&d_addrs, &d_tgt, &d_flags, &mut d_out, n as u32)) }.map_err(fmt_err)?;
        let out = self.dev.dtoh_sync_copy(&d_out).map_err(fmt_err)?;

        for (gpu, (cpu, addr, pattern, placement, lookalikes)) in out.iter().zip(&cases) {
            if (*gpu != 0) != *cpu {
                return Err(format!(
                    "pattern matching FAILED: GPU says {} for {pattern} in {addr} ({placement}, look-alikes {lookalikes})",
                    if *gpu != 0 { "match" } else { "no match" }
                ));
            }
        }
        Ok(cases.iter().filter(|c| c.0).count())
    }

    /// Upload the phrase hash table and switch this Gpu to word-list mode
    pub fn set_words(&mut self, targets: Arc<WordTargets>) -> Result<(), String> {
        let (table, ht_bits) = words::build_hash_table(&targets.keys);
        if ht_bits > 31 {
            return Err("too many phrases for the GPU hash table".into());
        }
        let bytes = table.len() * 8;
        let ht = self
            .dev
            .htod_copy(table)
            .map_err(|e| format!("{e:?} (the phrase table needs {} MB of GPU memory)", bytes >> 20))?;
        let shift = 64 - 5 * targets.key_chars as u32;
        self.words = Some(WordGpu { ht, ht_bits, shift, targets });
        Ok(())
    }

    /// Leave word-list mode and free the phrase table
    pub fn clear_words(&mut self) {
        self.words = None;
    }

    /// Keys per launch and launch settings for a search kernel
    fn launch_size(&self, name: &str) -> (u64, LaunchConfig) {
        let blocks = self.grids.iter().find(|g| g.0 == name).map_or(TARGET_BLOCKS, |g| g.1);
        let cfg = LaunchConfig { grid_dim: (blocks, 1, 1), block_dim: (THREADS, 1, 1), shared_mem_bytes: 0 };
        (blocks as u64 * THREADS as u64 * self.iters as u64, cfg)
    }

    /// Word-list search: probe the phrase table for every key, verify candidates on the CPU
    fn run_words(&mut self, shared: &Shared, tx: mpsc::Sender<AddressMatch>) -> Result<(), String> {
        let mut rng = rand::thread_rng();
        let (per_launch, launch_cfg) = self.launch_size("search_words");
        let (ht_bits, shift, targets) = {
            let w = self.words.as_ref().ok_or("phrase table not loaded")?;
            (w.ht_bits, w.shift, Arc::clone(&w.targets))
        };

        while shared.keep_alive.load(Ordering::Relaxed) {
            let mut prefix = Zeroizing::new([0u8; 24]);
            rng.fill_bytes(&mut *prefix);
            let p = |i: usize| u64::from_le_bytes(prefix[i * 8..i * 8 + 8].try_into().unwrap());

            self.dev.memset_zeros(&mut self.out).map_err(fmt_err)?;
            let f = self.dev.get_func("vanity", "search_words").ok_or("kernel search_words missing")?;
            let ht = &self.words.as_ref().ok_or("phrase table not loaded")?.ht;
            unsafe {
                f.launch(
                    launch_cfg,
                    (&self.table, p(0), p(1), p(2), ht, ht_bits, shift, self.iters, &mut self.out),
                )
            }
            .map_err(fmt_err)?;
            let res = self.dev.dtoh_sync_copy(&self.out).map_err(fmt_err)?;
            shared.attempts.fetch_add(per_launch, Ordering::Relaxed);

            let count = (res[0] as usize).min(OUT_CAP);
            for k in 0..count {
                let mut seed = Zeroizing::new([0u8; 32]);
                seed[..24].copy_from_slice(&prefix[..]);
                seed[24..].copy_from_slice(&res[1 + k].to_le_bytes());

                // Re-derive on the CPU and check the whole phrase against the word list
                let pk = SigningKey::from_bytes(&seed).verifying_key().to_bytes();
                let addr = encode_address(&pk);
                let phrase = &addr[..targets.phrase_len];
                if let Some(parts) = targets.segment(phrase) {
                    let found = vec![(phrase.to_string(), Placement::Start)];
                    if !shared.report(&tx, &addr, &seed, found, Some(parts.join(" "))) {
                        return Ok(());
                    }
                    // One key per launch: the others share most of its seed (see keep_rarest)
                    if !shared.all_hits {
                        break;
                    }
                }
            }
        }
        Ok(())
    }

    pub fn run(
        &mut self,
        shared: &Shared,
        tx: mpsc::Sender<AddressMatch>,
        placement: &SearchPlacement,
    ) -> Result<(), String> {
        if self.words.is_some() {
            return self.run_words(shared, tx);
        }
        let mut rng = rand::thread_rng();
        // Patterns at the start only: a few key bits decide, no address needed
        let prefix_only = !placement.anywhere && !placement.end;
        let name = match (prefix_only, shared.lookalikes) {
            (true, true) => "search_words",
            (true, false) => "search_prefix",
            (false, _) => "search",
        };
        let (per_launch, launch_cfg) = self.launch_size(name);

        // Look-alike spellings at the start: (table, log2 of its size, key shift)
        let mut spellings: Option<(CudaSlice<u64>, u32, u32)> = None;
        // Patterns now on the GPU. They change only when --once removes one.
        let mut uploaded: Option<Vec<String>> = None;

        while shared.keep_alive.load(Ordering::Relaxed) {
            let targets: Vec<String> = match shared.targets.read() {
                Ok(t) => t.clone(),
                Err(_) => return Ok(()),
            };
            if targets.is_empty() {
                break;
            }

            if uploaded.as_ref() != Some(&targets) {
                match name {
                    "search_words" => {
                        let (keys, chars) = spelling_keys(&targets);
                        let (table, bits) = words::build_hash_table(&keys);
                        let ht = self.dev.htod_copy(table).map_err(fmt_err)?;
                        spellings = Some((ht, bits, 64 - 5 * chars as u32));
                    }
                    "search_prefix" => {
                        let mut pairs = vec![0u64; MAX_TARGETS * 2];
                        for (i, t) in targets.iter().enumerate() {
                            let chars = t.len().min(words::MAX_KEY_CHARS);
                            let shift = 64 - 5 * chars as u32;
                            let value = t.bytes().take(chars).fold(0u64, |v, c| (v << 5) | base32_value(c));
                            pairs[2 * i] = u64::MAX << shift;
                            pairs[2 * i + 1] = value << shift;
                        }
                        self.dev.htod_sync_copy_into(&pairs, &mut self.pairs).map_err(fmt_err)?;
                    }
                    _ => {
                        let words: Vec<u64> =
                            targets.iter().flat_map(|t| pattern_words(t, shared.lookalikes)).collect();
                        let mut dst = self.tgt.slice_mut(..words.len());
                        self.dev.htod_sync_copy_into(&words, &mut dst).map_err(fmt_err)?;
                    }
                }
                uploaded = Some(targets.clone());
            }
            let maxlen = targets.iter().map(|t| t.len()).max().unwrap_or(0);

            // Whether every GPU hit should pass the CPU check. Prefix searches compare at most
            // 12 characters (or, with look-alikes, the shortest pattern's length) on the GPU.
            let shortest = targets.iter().map(|t| t.len()).min().unwrap_or(0);
            let all_exact = !prefix_only
                || if shared.lookalikes {
                    maxlen == shortest && maxlen <= words::MAX_KEY_CHARS
                } else {
                    maxlen <= words::MAX_KEY_CHARS
                };
            let cfg = flags(&targets, placement, shared.lookalikes);

            let mut prefix = Zeroizing::new([0u8; 24]);
            rng.fill_bytes(&mut *prefix);
            let p = |i: usize| u64::from_le_bytes(prefix[i * 8..i * 8 + 8].try_into().unwrap());

            self.dev.memset_zeros(&mut self.out).map_err(fmt_err)?;
            let f = self.dev.get_func("vanity", name).ok_or("search kernel missing")?;
            if let Some((ht, bits, shift)) = &spellings {
                unsafe {
                    f.launch(
                        launch_cfg,
                        (&self.table, p(0), p(1), p(2), ht, *bits, *shift, self.iters, &mut self.out),
                    )
                }
            } else if prefix_only {
                let nt = targets.len() as u32;
                unsafe {
                    f.launch(
                        launch_cfg,
                        (&self.table, p(0), p(1), p(2), &self.pairs, nt, self.iters, &mut self.out),
                    )
                }
            } else {
                unsafe {
                    f.launch(
                        launch_cfg,
                        (&self.table, p(0), p(1), p(2), &self.tgt, cfg, self.iters, &mut self.out),
                    )
                }
            }
            .map_err(fmt_err)?;
            let res = self.dev.dtoh_sync_copy(&self.out).map_err(fmt_err)?;
            shared.attempts.fetch_add(per_launch, Ordering::Relaxed);

            let count = (res[0] as usize).min(OUT_CAP);
            let mut hits = Vec::new();
            for k in 0..count {
                let mut seed = Zeroizing::new([0u8; 32]);
                seed[..24].copy_from_slice(&prefix[..]);
                seed[24..].copy_from_slice(&res[1 + k].to_le_bytes());

                // Re-derive on the CPU: only verified matches are ever reported
                let pk = SigningKey::from_bytes(&seed).verifying_key().to_bytes();
                let addr = encode_address(&pk);
                if let Some(found) = check_address(&addr, &targets, placement, shared.lookalikes) {
                    if shared.accepts(&addr) {
                        hits.push(Hit { seed, addr, found });
                    }
                } else if all_exact {
                    shared.rejected.fetch_add(1, Ordering::Relaxed);
                }
            }
            if !shared.all_hits {
                keep_rarest(&mut hits, shared.lookalikes);
            }
            for hit in hits {
                if !shared.report(&tx, &hit.addr, &hit.seed, hit.found, None) {
                    return Ok(());
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(t: &[&str]) -> (Vec<u64>, usize) {
        spelling_keys(&t.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn expects_speed_by_size_and_clock() {
        assert_eq!(expected_rate(170, 2_407_000), 690e6); // RTX 5090
        assert!((80e6..90e6).contains(&expected_rate(28, 1_777_000))); // RTX 3060
    }

    #[test]
    fn the_gpu_code_suits_every_supported_card_and_setting() {
        // The top window holds what is left of the scalar, plus a carry. That is at most
        // 2^(wbits - 1), the table's largest entry, only if it has fewer than wbits bits.
        for wbits in 2..=16 {
            assert!(255 - (windows(wbits) - 1) * wbits < wbits, "window size {wbits}");
        }
        assert_eq!([2, 15, 16].map(windows), [128, 18, 16]);
        let header = |code: &str, name: &str| code.lines().find(|l| l.starts_with(name)).map(String::from).unwrap();
        // The RTX 30 series, and any driver that knows it
        let suits = |code: &str| header(code, ".target") == ".target sm_80" && header(code, ".version") == ".version 7.0";
        assert!(suits(&unpack(falcon_gpu::PROGRAM)));
        for (batch, wbits) in [(64, 16), (1, 2), (40, 9)] {
            let code = kernel(batch, wbits);
            assert!(suits(&code));
            assert!(!code.contains("100000000"), "a setting was not filled in");
            for value in [batch, wbits, windows(wbits)] {
                assert!(code.contains(&format!(", {value};")));
            }
        }
    }

    #[test]
    fn spelling_keys_cover_every_variant() {
        let key = |s: &str| s.bytes().fold(0u64, |k, c| (k << 5) | base32_value(c));
        let mut want: Vec<u64> =
            ["WALE", "W4LE", "WAL3", "W4L3"].iter().map(|s| key(s)).collect();
        want.sort_unstable();
        assert_eq!(keys(&["WALE"]), (want, 4));
        assert_eq!(keys(&["W4L"]), (vec![key("W4L")], 3)); // typed digits are literal
        assert_eq!(keys(&["ABC", "AB"]).1, 2); // the shortest pattern sets the key length
        assert_eq!(keys(&["ABC", "AB"]).0.len(), 2);
        let (k, n) = keys(&["AAAAAAAAAAAAAAA"]);
        assert_eq!((k.len(), n), (4096, 12));
    }

    #[test]
    fn pattern_words_pack_12_characters_per_chunk() {
        let w = pattern_words("ABZ", true);
        assert_eq!(w[0], 3);
        assert_eq!(w[1], 1 << 54 | 25 << 49); // A = 0, B = 1, Z = 25
        assert_eq!(w[2], 28 << 59 | 1 << 54 | 26 << 49); // A -> 4 = 28, Z -> 2 = 26
        assert_eq!(w[3], 0x7fff << 49);
        assert_eq!(pattern_words("ABZ", false)[2], w[1]);
        let long = pattern_words(&"7".repeat(58), false);
        assert_eq!(long[0], 58);
        assert_eq!(long[1], 0xfff_ffff_ffff_ffff << 4); // 12 characters of value 31
        assert_eq!(long[13], 0x3_ffff_ffff_ffff << 14); // the last 10 characters
        assert_eq!(long[15], long[13]);
    }

    #[test]
    fn keeps_the_rarest_match_of_a_launch() {
        let hit = |id: u8, found: &[&str]| Hit {
            seed: [id; 32].into(),
            addr: String::new(),
            found: found.iter().map(|t| (t.to_string(), Placement::Start)).collect(),
        };
        let kept = |mut hits: Vec<Hit>, lookalikes| {
            keep_rarest(&mut hits, lookalikes);
            hits.iter().map(|h| h.seed[0]).collect::<Vec<_>>()
        };
        assert!(kept(vec![], false).is_empty());
        assert_eq!(kept(vec![hit(1, &["ABC"]), hit(2, &["ABC", "ABCDEFGH"]), hit(3, &["WXYZ"])], false), [2]);
        // With look-alikes, STAGE has 32 spellings and BLOCK only one
        assert_eq!(kept(vec![hit(1, &["BLOCK"]), hit(2, &["STAGE"])], true), [1]);
    }

    /// Needs an NVIDIA GPU: cargo test --release -- --ignored
    #[test]
    #[ignore]
    fn saves_one_key_per_launch() {
        use std::{collections::HashSet, thread, time::Duration};

        let start = SearchPlacement { start: true, anywhere: false, end: false };
        let end = SearchPlacement { start: false, anywhere: false, end: true };
        let list: Vec<String> = (0..26u8)
            .flat_map(|a| (0..26u8).map(move |b| format!("{}{}", (b'A' + a) as char, (b'A' + b) as char)))
            .collect();
        let config = words::WordConfig {
            phrase_len: 4,
            max_parts: 2,
            min_word_len: 2,
            max_words: 5,
            filter: false,
            max_targets: 1000,
        };
        let phrases = Arc::new(words::build(&list.join("\n"), &config).unwrap());

        let mut gpu = Gpu::new(GpuSettings::default(), 4).unwrap();
        // Four-character patterns match about 16 times per launch
        for (name, placement, targets, lookalikes) in [
            ("prefix", &start, vec!["ABCD"], false),
            ("end", &end, vec!["ABCA"], false),
            ("look-alikes", &start, vec!["STAG"], true),
            ("words", &start, vec![], false),
        ] {
            if name == "words" {
                gpu.set_words(Arc::clone(&phrases)).unwrap();
            }
            let targets = targets.iter().map(|t| t.to_string()).collect();
            let shared = Shared::new(targets, name == "words", lookalikes);
            let (tx, rx) = mpsc::channel();
            thread::scope(|s| {
                s.spawn(|| {
                    thread::sleep(Duration::from_secs(2));
                    shared.keep_alive.store(false, Ordering::Relaxed);
                });
                gpu.run(&shared, tx, placement).unwrap();
            });
            let phrases: Vec<String> = rx.iter().map(|m| m.mnemonic.expose().to_string()).collect();
            // The first 17 words hold 187 of the 192 bits that keys of one launch share
            let launches: HashSet<Vec<&str>> =
                phrases.iter().map(|p| p.split(' ').take(17).collect()).collect();
            println!("{name}: {} keys from {} launches", phrases.len(), launches.len());
            assert!(phrases.len() > 20, "{name}");
            assert_eq!(phrases.len(), launches.len(), "{name}");
        }
    }
}

