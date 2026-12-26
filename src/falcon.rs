//! Falcon-1024 accounts, which sign with a method that should withstand quantum computers.
//!
//! Like any account they start with 32 random bytes, written down as 25 words. The rest is
//! different, so the same words give another address than in an ordinary account:
//!
//!   seed    = SHA-512/256("PQK" "f1" bytes), for Falcon's key generation
//!   address = SHA-512/256("PQA" "f1" salt public_key)
//!
//! The salt is the lowest one that gives an address which is not a point on the Ed25519 curve,
//! so that no ordinary key can sign for it. This is how go-algorand 5.1 does it: see
//! `cmd/algokey/salted_scheme.go` and `data/basics/salted_address.go` there.
//!
//! Falcon's key generation draws two random polynomials until they pass a few tests, which takes
//! about 19 attempts, and then solves an equation, which takes far longer than all of those.
//! A search only makes the first attempt for each seed, and skips the equation, as the address
//! does not depend on its solution. Only when an address matches, Algorand's own copy of the Falcon
//! library generates the key from the start, and that has to give the same address.

use std::{
    f64::consts::PI,
    ffi::{c_int, c_uint, c_void},
    sync::LazyLock,
};

use ed25519_dalek::VerifyingKey;
use sha2::{Digest, Sha512_256};
use zeroize::{Zeroize, Zeroizing};

use crate::encode_address;

/// Name of the signature method in Algorand's hashes
const SCHEME: &[u8] = b"f1";
const LOGN: u32 = 10;
/// Coefficients of a polynomial
pub(crate) const N: usize = 1 << LOGN;
/// The coefficients of a public key are numbers modulo this prime
pub(crate) const Q: u32 = 12289;
pub const PUBLIC_KEY_LEN: usize = 1793;
const PRIVATE_KEY_LEN: usize = 2305;
/// Largest squared length of a usable key's polynomials (and of a second vector made from them)
pub(crate) const MAX_NORM: f64 = 16822.4121;
/// Coefficients of a usable key are smaller than this
const COEFFICIENT_LIMIT: i8 = 16;
/// Part of the addresses that pass `try_seeds` whose key turns out to be usable. For the others
/// the equation has no solution that is small enough. Measured: see `most_attempts_are_usable`.
pub const USABLE: f64 = 0.912;

// ---------------------------------------------------------------------------
// The Falcon library
// ---------------------------------------------------------------------------

/// `shake256_context` in `falcon.h`
#[repr(C)]
struct Shake([u64; 26]);

extern "C" {
    fn shake256_init_prng_from_seed(sc: *mut Shake, seed: *const c_void, seed_len: usize);
    fn falcon_keygen_make(
        rng: *mut Shake,
        logn: c_uint,
        privkey: *mut c_void,
        privkey_len: usize,
        pubkey: *mut c_void,
        pubkey_len: usize,
        tmp: *mut c_void,
        tmp_len: usize,
    ) -> c_int;
}

/// FALCON_TMPSIZE_KEYGEN(10)
const KEYGEN_TMP: usize = 31 * N + 7;

pub type PublicKey = [u8; PUBLIC_KEY_LEN];

/// Seed of the key generation for 32 random bytes
pub(crate) fn key_seed(entropy: &[u8; 32]) -> Zeroizing<[u8; 32]> {
    Zeroizing::new(Sha512_256::new().chain_update(b"PQK").chain_update(SCHEME).chain_update(entropy).finalize().into())
}

/// Private and public key for a seed, from the library that Algorand uses
fn generate(seed: &[u8; 32]) -> Option<(Zeroizing<Vec<u8>>, PublicKey)> {
    let mut rng = Shake([0; 26]);
    let mut private = Zeroizing::new(vec![0u8; PRIVATE_KEY_LEN]);
    let mut public = [0u8; PUBLIC_KEY_LEN];
    let mut tmp = Zeroizing::new(vec![0u8; KEYGEN_TMP]);
    // Sound: every buffer has the size that is passed along, and the library needs no alignment
    let code = unsafe {
        shake256_init_prng_from_seed(&mut rng, seed.as_ptr().cast(), seed.len());
        falcon_keygen_make(
            &mut rng,
            LOGN,
            private.as_mut_ptr().cast(),
            private.len(),
            public.as_mut_ptr().cast(),
            public.len(),
            tmp.as_mut_ptr().cast(),
            tmp.len(),
        )
    };
    rng.0.zeroize();
    (code == 0).then_some((private, public))
}

/// The address with this salt, before it is written as text
fn salted_address(public_key: &PublicKey, salt: u8) -> [u8; 32] {
    Sha512_256::new().chain_update(b"PQA").chain_update(SCHEME).chain_update([salt]).chain_update(public_key).finalize().into()
}

/// The address of a public key, before it is written as text, and its salt
pub(crate) fn address_bytes(public_key: &PublicKey) -> Option<([u8; 32], u8)> {
    // An Ed25519 key is a point on the curve, and only that is checked here
    (0..=255).map(|salt| (salted_address(public_key, salt), salt)).find(|(a, _)| VerifyingKey::from_bytes(a).is_err())
}

/// The address that belongs to 32 random bytes, worked out in full with Algorand's library
pub fn address(entropy: &[u8; 32]) -> Option<String> {
    let (_, public) = generate(&key_seed(entropy))?;
    Some(encode_address(&address_bytes(&public)?.0))
}

// ---------------------------------------------------------------------------
// The shortcut for searches
// ---------------------------------------------------------------------------

/// Falcon's table for drawing coefficients: a random 63-bit number below entry 0 gives 0. If
/// not, another one gives 1, plus 1 for each of the further entries that it is below. The
/// original has 27 entries, but from 16 up a coefficient makes the key unusable anyway.
pub(crate) const GAUSS: [u64; 16] = [
    1283868770400643928, 6416574995475331444, 4078260278032692663, 2353523259288686585, 1227179971273316331,
    575931623374121527, 242543240509105209, 91437049221049666, 30799446349977173, 9255276791179340, 2478152334826140,
    590642893610164, 125206034929641, 23590435911403, 3948334035941, 586753615614,
];

const LOW_63: u64 = u64::MAX >> 1;
/// 64-bit numbers from one round of SHAKE256
const RATE: usize = 17;
/// Coefficients are drawn from two rounds at a time, as each needs two numbers
const DRAWS: usize = 122;
/// Enough for both polynomials and 26 that are drawn again (see `draw_again`)
const SAMPLES: usize = DRAWS * RATE;

const ROUND_CONSTANTS: [u64; 24] = [
    0x0000000000000001, 0x0000000000008082, 0x800000000000808a, 0x8000000080008000, 0x000000000000808b,
    0x0000000080000001, 0x8000000080008081, 0x8000000000008009, 0x000000000000008a, 0x0000000000000088,
    0x0000000080008009, 0x000000008000000a, 0x000000008000808b, 0x800000000000008b, 0x8000000000008089,
    0x8000000000008003, 0x8000000000008002, 0x8000000000000080, 0x000000000000800a, 0x800000008000000a,
    0x8000000080008081, 0x8000000000008080, 0x0000000080000001, 0x8000000080008008,
];

/// `L` numbers that go through the same steps at once. Hashing takes most of the time of a
/// search, and what the compiler makes of plain loops is several times slower than this.
trait Lanes<const L: usize>: Copy {
    fn new(values: [u64; L]) -> Self;
    fn get(self) -> [u64; L];
    fn xor3(self, b: Self, c: Self) -> Self;
    /// self ^ (!b & c)
    fn choose(self, b: Self, c: Self) -> Self;
    fn rotate_left(self, bits: u32) -> Self;
}

impl<const L: usize> Lanes<L> for [u64; L] {
    #[inline(always)]
    fn new(values: [u64; L]) -> Self {
        values
    }
    #[inline(always)]
    fn get(self) -> [u64; L] {
        self
    }
    #[inline(always)]
    fn xor3(self, b: Self, c: Self) -> Self {
        std::array::from_fn(|i| self[i] ^ b[i] ^ c[i])
    }
    #[inline(always)]
    fn choose(self, b: Self, c: Self) -> Self {
        std::array::from_fn(|i| self[i] ^ (!b[i] & c[i]))
    }
    #[inline(always)]
    fn rotate_left(self, bits: u32) -> Self {
        self.map(|x| x.rotate_left(bits))
    }
}

/// Sound: only used by the functions below that are for processors with these instructions, and
/// arrays have the same size as the registers they are copied to
#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::Lanes;
    use std::{arch::x86_64::*, mem::transmute};

    impl Lanes<4> for __m256i {
        #[inline(always)]
        fn new(values: [u64; 4]) -> Self {
            unsafe { transmute(values) }
        }
        #[inline(always)]
        fn get(self) -> [u64; 4] {
            unsafe { transmute(self) }
        }
        #[inline(always)]
        fn xor3(self, b: Self, c: Self) -> Self {
            unsafe { _mm256_xor_si256(self, _mm256_xor_si256(b, c)) }
        }
        #[inline(always)]
        fn choose(self, b: Self, c: Self) -> Self {
            unsafe { _mm256_xor_si256(self, _mm256_andnot_si256(b, c)) }
        }
        #[inline(always)]
        fn rotate_left(self, bits: u32) -> Self {
            unsafe {
                let left = _mm256_sll_epi64(self, _mm_cvtsi32_si128(bits as i32));
                _mm256_or_si256(left, _mm256_srl_epi64(self, _mm_cvtsi32_si128(64 - bits as i32)))
            }
        }
    }

    impl Lanes<8> for __m512i {
        #[inline(always)]
        fn new(values: [u64; 8]) -> Self {
            unsafe { transmute(values) }
        }
        #[inline(always)]
        fn get(self) -> [u64; 8] {
            unsafe { transmute(self) }
        }
        #[inline(always)]
        fn xor3(self, b: Self, c: Self) -> Self {
            unsafe { _mm512_ternarylogic_epi64::<0x96>(self, b, c) }
        }
        #[inline(always)]
        fn choose(self, b: Self, c: Self) -> Self {
            unsafe { _mm512_ternarylogic_epi64::<0xd2>(self, b, c) }
        }
        #[inline(always)]
        fn rotate_left(self, bits: u32) -> Self {
            unsafe { _mm512_rolv_epi64(self, _mm512_set1_epi64(bits as i64)) }
        }
    }
}

/// Keccak-f[1600] on `L` states
#[inline(always)]
fn keccak<const L: usize, V: Lanes<L>>(s: &mut [V; 25]) {
    let zero = V::new([0; L]);
    for constant in ROUND_CONSTANTS {
        let mut c = [zero; 5];
        for x in 0..5 {
            c[x] = s[x].xor3(s[x + 5], s[x + 10]).xor3(s[x + 15], s[x + 20]);
        }
        let mut turned = c;
        for c in &mut turned {
            *c = c.rotate_left(1);
        }
        // Rotate each word and move it to its new place
        let mut b = [zero; 25];
        macro_rules! place {
            ($($from:literal $turn:literal $to:literal,)*) => {
                $(b[$to] = s[$from].xor3(c[($from + 4) % 5], turned[($from + 1) % 5]).rotate_left($turn);)*
            };
        }
        place! {
            0 0 0,   1 1 10,   2 62 20,  3 28 5,   4 27 15,
            5 36 16, 6 44 1,   7 6 11,   8 55 21,  9 20 6,
            10 3 7,  11 10 17, 12 43 2,  13 25 12, 14 39 22,
            15 41 23, 16 45 8, 17 15 18, 18 21 3,  19 8 13,
            20 18 14, 21 2 24, 22 61 9,  23 56 19, 24 14 4,
        }
        for y in [0, 5, 10, 15, 20] {
            for x in 0..5 {
                s[y + x] = b[y + x].choose(b[y + (x + 1) % 5], b[y + (x + 2) % 5]);
            }
        }
        s[0] = s[0].xor3(V::new([constant; L]), zero);
    }
}

/// Draw `SAMPLES` coefficients for each of `L` seeds
#[inline(always)]
fn draw<const L: usize, V: Lanes<L>>(seeds: &[[u8; 32]; L], samples: &mut [[i8; L]]) {
    let mut state = [V::new([0; L]); 25];
    for w in 0..4 {
        let word = |seed: &[u8; 32]| u64::from_le_bytes(seed[8 * w..8 * w + 8].try_into().expect("8 bytes"));
        state[w] = V::new(std::array::from_fn(|i| word(&seeds[i])));
    }
    // The marks of SHAKE256 for the end of its input
    state[4] = V::new([0x1f; L]);
    state[16] = V::new([1 << 63; L]);

    let mut words = [[0u64; L]; 2 * RATE];
    for samples in samples.chunks_exact_mut(RATE) {
        for half in words.chunks_exact_mut(RATE) {
            keccak(&mut state);
            for (word, s) in half.iter_mut().zip(state) {
                *word = s.get();
            }
        }
        for (sample, pair) in samples.iter_mut().zip(words.chunks_exact(2)) {
            let mut value = [1u64; L];
            for limit in &GAUSS[1..] {
                for i in 0..L {
                    value[i] += ((pair[1][i] & LOW_63) < *limit) as u64;
                }
            }
            for i in 0..L {
                let value = if pair[0][i] & LOW_63 < GAUSS[0] { 0 } else { value[i] as i8 };
                sample[i] = if pair[0][i] >> 63 == 1 { -value } else { value };
            }
        }
    }
}

/// Take a polynomial from the samples. The sum of its coefficients has to be odd, so Falcon
/// draws the last one again until it is. None if a coefficient is too large, or in the
/// unlikely case that the samples run out.
fn draw_again(samples: &mut impl Iterator<Item = i8>, poly: &mut [i8; N]) -> Option<()> {
    let mut odd = 0;
    let (last, others) = poly.split_last_mut().expect("not empty");
    for p in others {
        *p = samples.next()?;
        odd ^= *p & 1;
    }
    *last = samples.find(|s| odd ^ (s & 1) == 1)?;
    poly.iter().all(|p| p.abs() < COEFFICIENT_LIMIT).then_some(())
}

/// The first `LOGN` bits of a number in reverse
pub(crate) fn reversed(i: usize) -> usize {
    i.reverse_bits() >> (usize::BITS - LOGN)
}

/// Powers of e^(i pi / N) as cosines and sines, in the order that `second_norm` needs
pub(crate) static CIRCLE: LazyLock<([f64; N], [f64; N])> = LazyLock::new(|| {
    let angle = |i| reversed(i) as f64 * PI / N as f64;
    (std::array::from_fn(|i| angle(i).cos()), std::array::from_fn(|i| angle(i).sin()))
});

pub(crate) fn power(base: u32, exponent: u32) -> u32 {
    (0..exponent).fold(1, |p, _| p * base % Q)
}

/// Powers of a 2N-th root of 1 modulo Q, and of its inverse, in the order that `ntt` and
/// `inverse_ntt` need. 11 is a generator: its powers are all the numbers from 1 to Q - 1.
pub(crate) static ROOTS: LazyLock<([u32; N], [u32; N])> = LazyLock::new(|| {
    let root = power(11, (Q - 1) / (2 * N as u32));
    let inverse = power(root, Q - 2);
    (std::array::from_fn(|i| power(root, reversed(i) as u32)), std::array::from_fn(|i| power(inverse, reversed(i) as u32)))
});

/// Squared length of the vector that Falcon's signing depends on:
/// (q f* / (f f* + g g*), q g* / (f f* + g g*)), where * mirrors a polynomial.
///
/// It is worked out from the values of f and g at the N roots of x^N + 1. The transform takes
/// f + i g, so with F and G for the values of f and g, it gives F + iG at one root and the
/// mirror image of F - iG at the opposite one. Their squared lengths add up to 2 (|F|^2 + |G|^2).
#[inline(always)]
fn second_norm(f: &[i8; N], g: &[i8; N]) -> f64 {
    let mut re = [0f64; N];
    let mut im = [0f64; N];
    for i in 0..N {
        re[i] = f[i] as f64;
        im[i] = g[i] as f64;
    }
    let (cos, sin) = &*CIRCLE;
    let (mut groups, mut half) = (1, N / 2);
    while half > 0 {
        for (i, (re, im)) in re.chunks_exact_mut(2 * half).zip(im.chunks_exact_mut(2 * half)).enumerate() {
            let (c, s) = (cos[groups + i], sin[groups + i]);
            let ((re1, re2), (im1, im2)) = (re.split_at_mut(half), im.split_at_mut(half));
            for (((a, b), x), y) in re1.iter_mut().zip(im1).zip(re2).zip(im2) {
                let (u, v) = (*x * c - *y * s, *x * s + *y * c);
                (*x, *y) = (*a - u, *b - v);
                (*a, *b) = (*a + u, *b + v);
            }
        }
        (groups, half) = (groups * 2, half / 2);
    }
    let mut squares = [0f64; N];
    for i in 0..N {
        squares[i] = re[i] * re[i] + im[i] * im[i];
    }
    let sum: f64 = (0..N / 2).map(|i| 1.0 / (squares[i] + squares[N - 1 - i])).sum();
    sum * 4.0 * Q as f64 * Q as f64 / N as f64
}

/// Values of a polynomial at the roots of x^N + 1 modulo Q
#[inline(always)]
fn ntt(a: &mut [u32; N]) {
    let roots = &ROOTS.0;
    let (mut groups, mut half) = (1, N / 2);
    while half > 0 {
        for (i, a) in a.chunks_exact_mut(2 * half).enumerate() {
            let root = roots[groups + i];
            let (low, high) = a.split_at_mut(half);
            for (x, y) in low.iter_mut().zip(high) {
                let t = *y * root % Q;
                *y = (*x + Q - t) % Q;
                *x = (*x + t) % Q;
            }
        }
        (groups, half) = (groups * 2, half / 2);
    }
}

/// The polynomial with these values
#[inline(always)]
fn inverse_ntt(a: &mut [u32; N]) {
    let roots = &ROOTS.1;
    let (mut groups, mut half) = (N / 2, 1);
    while groups > 0 {
        for (i, a) in a.chunks_exact_mut(2 * half).enumerate() {
            let root = roots[groups + i];
            let (low, high) = a.split_at_mut(half);
            for (x, y) in low.iter_mut().zip(high) {
                let t = *x + Q - *y;
                *x = (*x + *y) % Q;
                *y = t * root % Q;
            }
        }
        (groups, half) = (groups / 2, half * 2);
    }
    let scale = Q - (Q - 1) / N as u32; // 1 / N
    a.iter_mut().for_each(|a| *a = *a * scale % Q);
}

/// The public key g / f, or None if f has no inverse
#[inline(always)]
fn public_key(f: &[i8; N], g: &[i8; N]) -> Option<PublicKey> {
    let values = |p: &[i8; N]| {
        let mut v = [0u32; N];
        for (v, &p) in v.iter_mut().zip(p) {
            *v = (Q as i32 + p as i32) as u32 % Q;
        }
        ntt(&mut v);
        v
    };
    let (f, mut h) = (values(f), values(g));
    // One inversion for all: invert the product, then take the values out one by one
    let mut products = [1u32; N];
    for i in 1..N {
        products[i] = products[i - 1] * f[i - 1] % Q;
    }
    let product = products[N - 1] * f[N - 1] % Q;
    if product == 0 {
        return None;
    }
    let (mut inverse, mut base, mut bits) = (1, product, Q - 2);
    while bits > 0 {
        if bits & 1 == 1 {
            inverse = inverse * base % Q;
        }
        (base, bits) = (base * base % Q, bits >> 1);
    }
    for i in (0..N).rev() {
        h[i] = h[i] * (inverse * products[i] % Q) % Q;
        inverse = inverse * f[i] % Q;
    }
    inverse_ntt(&mut h);

    // 14 bits per coefficient, after a byte that stands for the size
    let mut key = [LOGN as u8; PUBLIC_KEY_LEN];
    for (key, h) in key[1..].chunks_exact_mut(7).zip(h.chunks_exact(4)) {
        let bits = h.iter().fold(0u64, |bits, &h| bits << 14 | h as u64);
        key.copy_from_slice(&bits.to_be_bytes()[1..]);
    }
    Some(key)
}

/// Seeds that are tried together
pub const SEEDS: usize = 8;

/// The key of a seed for which Falcon accepts the first two polynomials it draws, except that the
/// equation has not been solved
pub struct Attempt {
    /// Which of the seeds
    pub index: usize,
    pub key: PublicKey,
    /// Length of the second vector, up to `MAX_NORM`
    pub(crate) norm: f64,
}

#[inline(always)]
fn try_lanes<const L: usize, V: Lanes<L>>(seeds: &[[u8; 32]; L], first: usize, limit: f64, out: &mut Vec<Attempt>) {
    let mut samples = Zeroizing::new([[0i8; L]; SAMPLES]);
    draw::<L, V>(seeds, &mut *samples);
    let (mut f, mut g) = (Zeroizing::new([0i8; N]), Zeroizing::new([0i8; N]));
    for lane in 0..L {
        let mut stream = samples.iter().map(|s| s[lane]);
        if draw_again(&mut stream, &mut f).and_then(|()| draw_again(&mut stream, &mut g)).is_none() {
            continue;
        }
        let length: i32 = f.iter().chain(&*g).map(|&p| p as i32 * p as i32).sum();
        if length as f64 > MAX_NORM {
            continue;
        }
        let norm = second_norm(&f, &g);
        if norm < limit {
            if let Some(key) = public_key(&f, &g) {
                out.push(Attempt { index: first + lane, key, norm });
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
fn try_avx512(seeds: &[[u8; 32]; SEEDS], limit: f64, out: &mut Vec<Attempt>) {
    try_lanes::<8, std::arch::x86_64::__m512i>(seeds, 0, limit, out);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn try_avx2(seeds: &[[u8; 32]; SEEDS], limit: f64, out: &mut Vec<Attempt>) {
    try_halves::<std::arch::x86_64::__m256i>(seeds, limit, out);
}

#[inline(always)]
fn try_halves<V: Lanes<4>>(seeds: &[[u8; 32]; SEEDS], limit: f64, out: &mut Vec<Attempt>) {
    const HALF: usize = SEEDS / 2;
    for first in [0, HALF] {
        let half: &[[u8; 32]; HALF] = seeds[first..first + HALF].try_into().expect("half of the seeds");
        try_lanes::<4, V>(half, first, limit, out);
    }
}

/// `try_seeds` with another limit than `MAX_NORM`
pub(crate) fn try_seeds_up_to(seeds: &[[u8; 32]; SEEDS], limit: f64, out: &mut Vec<Attempt>) {
    #[cfg(target_arch = "x86_64")]
    {
        // Sound: the processor has been asked whether it knows these instructions
        if is_x86_feature_detected!("avx512f") {
            return unsafe { try_avx512(seeds, limit, out) };
        }
        if is_x86_feature_detected!("avx2") {
            return unsafe { try_avx2(seeds, limit, out) };
        }
    }
    try_halves::<[u64; 4]>(seeds, limit, out);
}

/// Make the first attempt at a key for each of these seeds, and add those that worked to `out`.
/// About 1 in 17 does.
pub fn try_seeds(seeds: &[[u8; 32]; SEEDS], out: &mut Vec<Attempt>) {
    try_seeds_up_to(seeds, MAX_NORM, out);
}

/// Counts the addresses that a search has really checked: `USABLE` of those it has seen
#[derive(Default)]
pub struct Counter {
    seen: u64,
    counted: u64,
}

impl Counter {
    /// The number to add to the total
    pub fn add(&mut self, seen: usize) -> u64 {
        self.seen += seen as u64;
        let total = (self.seen as f64 * USABLE) as u64;
        total - std::mem::replace(&mut self.counted, total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use data_encoding::BASE64;
    use num_bigint::BigUint;
    use rand::RngCore;

    fn seed_from(first: u8) -> [u8; 32] {
        let mut seed = [0; 32];
        seed[0] = first;
        seed
    }

    /// From go-algorand 5.1.2, data/basics/salted_address_test.go
    #[test]
    fn known_addresses_of_seeds() {
        for (first, salt, address, off_curve) in [
            (3, 0, "KJGJA2DTCQH6LT2I2OH2YO5GIIBFC6JHX5O6UPA5ZZ5ZURFT3LHKMTRCEM", true),
            (1, 1, "GYBWVYVQIQF6CO7BUMG4UQ66DQYHASFOCA2P7PBYOIPKGWUZIBX4KA3TP4", true),
            (0, 255, "YJFADDEP6Z3WAWY6ZMLN6MF4T4NK3BXKCVLPCYB6C4SQHE76LLQSZ5JG7Q", true),
            (2, 2, "II4DO6IIP3EAEQMWJEOLOUU3VBRVCH3WF4MX6UCRUD36DOQJ3YSHA2DV5A", true),
            (255, 255, "3JXWI6BYYEO6WO6M7TC4SOZAZUWAD4RQO5GJ2ED6MYIEVVLOVJOETMGG4A", true),
            (1, 0, "FLX4VRWXQ65HD5G5BI2EPHJWMERHA2EBBQ7XMTZLATXH4XEOWPQSIYVIF4", false),
        ] {
            let (_, public) = generate(&seed_from(first)).unwrap();
            let bytes = salted_address(&public, salt);
            assert_eq!(encode_address(&bytes), address);
            assert_eq!(VerifyingKey::from_bytes(&bytes).is_err(), off_curve);
        }
    }

    /// From 32 bytes to the address: go-algorand 5.1.2, cmd/algokey/salted_test.go, and Algorand's
    /// JavaScript SDK, tests/pq_test_data/pqMnemonic.json
    #[test]
    fn known_addresses_of_phrases() {
        let count: [u8; 32] = std::array::from_fn(|i| i as u8 + 1);
        assert_eq!(address(&count).unwrap(), "ZEJ4BLG3XWAUUZQGCEDJLYIC6D2NCWHRSX5DJMDPE54PXXR7G3PCQTARXU");

        assert_eq!(crate::mnemonic(&[0; 32]).expose(), "abandon ".repeat(24) + "invest");
        assert_eq!(BASE64.encode(&*key_seed(&[0; 32])), "EI+JCEv/+Kyqo5yvW6O2A/u0KKtLp5wWIjAvS5sT488=");
        assert_eq!(address(&[0; 32]).unwrap(), "UGEDBJQD4LZF6OMFQDQ3BLY6CRX36Y75AZPDKJ3TTRU4TOGJ36EL34CWRI");
        let (_, public) = generate(&key_seed(&[0; 32])).unwrap();
        assert!(BASE64.encode(&public).starts_with("CpVKrhDXWlYOlB+L6hWQHh0OEiEs/gSptLZOJe5NVFuaucrNXcaBqtncHIpJOZLi"));
    }

    extern "C" {
        fn falcon_sign_dyn(
            rng: *mut Shake, sig: *mut c_void, sig_len: *mut usize, sig_type: c_int, privkey: *const c_void,
            privkey_len: usize, data: *const c_void, data_len: usize, tmp: *mut c_void, tmp_len: usize,
        ) -> c_int;
        fn falcon_verify(
            sig: *const c_void, sig_len: usize, sig_type: c_int, pubkey: *const c_void, pubkey_len: usize,
            data: *const c_void, data_len: usize, tmp: *mut c_void, tmp_len: usize,
        ) -> c_int;
    }

    #[test]
    fn keys_sign() {
        let (private, public) = generate(&key_seed(&[7; 32])).unwrap();
        let mut rng = Shake([0; 26]);
        let (mut signature, mut length, mut tmp) = (vec![0u8; 1500], 1500, vec![0u8; 100 * N]);
        let verify = |text: &[u8], signature: &[u8], tmp: &mut [u8]| unsafe {
            falcon_verify(
                signature.as_ptr().cast(), signature.len(), 1, public.as_ptr().cast(), public.len(), text.as_ptr().cast(),
                text.len(), tmp.as_mut_ptr().cast(), tmp.len(),
            )
        };
        let text = b"a payment";
        unsafe {
            shake256_init_prng_from_seed(&mut rng, text.as_ptr().cast(), text.len());
            let code = falcon_sign_dyn(
                &mut rng, signature.as_mut_ptr().cast(), &mut length, 1, private.as_ptr().cast(), private.len(),
                text.as_ptr().cast(), text.len(), tmp.as_mut_ptr().cast(), tmp.len(),
            );
            assert_eq!(code, 0);
        }
        signature.truncate(length);
        assert_eq!(verify(text, &signature, &mut tmp), 0);
        assert_ne!(verify(b"another one", &signature, &mut tmp), 0);
    }

    /// Is y the y-coordinate of a point on the curve? Straight from the definition: x^2 = (y^2 - 1) / (d y^2 + 1)
    fn on_curve(address: &[u8; 32]) -> bool {
        let one = BigUint::from(1u8);
        let p = (&one << 255u32) - 19u32;
        let inverse = |a: &BigUint| a.modpow(&(&p - 2u32), &p);
        let d = (&p - BigUint::from(121665u32)) * inverse(&BigUint::from(121666u32)) % &p;
        let y = (BigUint::from_bytes_le(address) % (&one << 255u32)) % &p;
        let y2 = &y * &y % &p;
        let x2 = (&y2 + &p - &one) * inverse(&((d * &y2 + &one) % &p)) % &p;
        x2.modpow(&((&p - &one) / 2u32), &p) != &p - &one
    }

    #[test]
    fn the_salt_avoids_the_curve() {
        let mut key = [0u8; PUBLIC_KEY_LEN];
        let mut salts = Vec::new();
        for _ in 0..200 {
            rand::thread_rng().fill_bytes(&mut key);
            let (address, salt) = address_bytes(&key).unwrap();
            assert!(!on_curve(&address));
            assert!((0..salt).all(|s| on_curve(&salted_address(&key, s))));
            salts.push(salt);
        }
        assert!(salts.contains(&0) && salts.iter().any(|&s| s > 2));
    }

    fn random_seeds() -> [[u8; 32]; SEEDS] {
        std::array::from_fn(|_| {
            let mut seed = [0; 32];
            rand::thread_rng().fill_bytes(&mut seed);
            seed
        })
    }

    /// Each kind of processor gets its own code
    #[test]
    fn every_processor_gets_the_same_result() {
        let mut found = 0;
        for _ in 0..200 {
            let seeds = random_seeds();
            let (mut a, mut b) = (Vec::new(), Vec::new());
            try_halves::<[u64; 4]>(&seeds, MAX_NORM, &mut a);
            try_seeds(&seeds, &mut b);
            let list = |v: &[Attempt]| v.iter().map(|a| (a.index, a.key)).collect::<Vec<_>>();
            assert!(list(&a) == list(&b));
            #[cfg(target_arch = "x86_64")]
            if is_x86_feature_detected!("avx2") {
                b.clear();
                unsafe { try_avx2(&seeds, MAX_NORM, &mut b) };
                assert!(list(&a) == list(&b));
            }
            found += a.len();
        }
        assert!((50..150).contains(&found), "{found}");
    }

    /// The polynomial f in a private key: 5 bits per coefficient, after the first byte
    fn f_of(private: &[u8]) -> [i8; N] {
        std::array::from_fn(|i| {
            let (byte, bit) = (1 + 5 * i / 8, 5 * i % 8);
            let bits = (private[byte] as u16) << 8 | private[byte + 1] as u16;
            ((bits << bit) as i16 >> 11) as i8
        })
    }

    /// Run `count` on every thread and add up what it returns
    fn on_all_threads<const K: usize>(count: impl Fn() -> [usize; K] + Sync) -> [usize; K] {
        let threads = std::thread::available_parallelism().map_or(4, |t| t.get());
        std::thread::scope(|s| {
            let work = || {
                crate::search::run_in_background(); // leave time for the other tests
                count()
            };
            let parts: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
            parts.into_iter().map(|p| p.join().unwrap()).fold([0; K], |a, b| std::array::from_fn(|i| a[i] + b[i]))
        })
    }

    /// Where the library uses the first polynomials it draws, the shortcut must find that key.
    /// Where it does not, the shortcut must find nothing, unless the equation has no solution.
    #[test]
    fn the_shortcut_misses_nothing() {
        let rounds = if cfg!(debug_assertions) { 2 } else { 20 };
        let [first, found, unsolved] = on_all_threads(|| {
            let mut counts = [0; 3];
            for _ in 0..rounds {
                let seeds = random_seeds();
                let mut attempts = Vec::new();
                try_seeds(&seeds, &mut attempts);
                for (i, seed) in seeds.iter().enumerate() {
                    let mut samples = vec![[0i8; 1]; SAMPLES];
                    draw::<1, [u64; 1]>(&[*seed], &mut samples);
                    let mut f = [0; N];
                    let drawn = draw_again(&mut samples.iter().map(|s| s[0]), &mut f).is_some();
                    let (private, public) = generate(seed).unwrap();
                    let attempt = attempts.iter().find(|a| a.index == i);
                    if drawn && f == f_of(&private) {
                        counts[0] += 1;
                        assert!(attempt.expect("the shortcut missed a key").key == public);
                        counts[1] += 1;
                    } else {
                        counts[2] += attempt.is_some() as usize;
                    }
                }
            }
            counts
        });
        println!("{first} keys from a first attempt, {found} found, {unsolved} attempts without a solution");
        assert!(first > 0 && unsolved < first);
    }

    #[test]
    fn most_attempts_are_usable() {
        let rounds = if cfg!(debug_assertions) { 25 } else { 500 };
        let [tried, usable] = on_all_threads(|| {
            let (mut counts, mut attempts) = ([0; 2], Vec::new());
            for _ in 0..rounds {
                let seeds = random_seeds();
                attempts.clear();
                try_seeds(&seeds, &mut attempts);
                for a in &attempts {
                    counts[0] += 1;
                    counts[1] += (generate(&seeds[a.index]).unwrap().1 == a.key) as usize;
                }
            }
            counts
        });
        let part = usable as f64 / tried as f64;
        println!("{usable} of {tried} attempts give the key: {part:.4}");
        assert!((part - USABLE).abs() < 5.0 * (USABLE * (1.0 - USABLE) / tried as f64).sqrt(), "{part}");
    }

    #[test]
    fn counts_only_usable_addresses() {
        let mut counter = Counter::default();
        let total: u64 = (0..10_000).map(|i| counter.add(i % 3)).sum();
        assert_eq!(total, (9999.0 * USABLE) as u64);
    }
}
