// Searches for ordinary addresses. The code in `common.cu` comes first.

// The settings of a search. The host writes their values over these three numbers when it loads
// the compiled code, and the driver then optimises them like constants. Inline assembly keeps the
// compiler from working with the numbers themselves. They must match SETTINGS in gpu.rs.
__device__ __forceinline__ int setting_batch() { int v; asm("mov.s32 %0, 1000000001;" : "=r"(v)); return v; }
__device__ __forceinline__ int setting_wbits() { int v; asm("mov.s32 %0, 1000000002;" : "=r"(v)); return v; }
__device__ __forceinline__ int setting_nwin() { int v; asm("mov.s32 %0, 1000000003;" : "=r"(v)); return v; }

// Keys that share one field inversion
#define BATCH setting_batch()
#define MAX_BATCH 64
// Signed-digit fixed-base scalar multiplication: window of WBITS bits, digits in [-HALF, HALF]
#define WBITS setting_wbits()
#define NWIN setting_nwin()
#define HALF (1 << (WBITS - 1))
#define ENT (HALF + 1)

__constant__ char B32[33] = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

// ---------------- Edwards25519 points (extended coordinates) ----------------
struct ge { fe X, Y, Z, T; };

// Complete addition, a = -1 (add-2008-hwcd-3). Only used to build the table.
__device__ ge ge_add(const ge &p, const ge &q, const fe &d2) {
    fe A = fe_mul(fe_sub(p.Y, p.X), fe_sub(q.Y, q.X));
    fe B = fe_mul(fe_add(p.Y, p.X), fe_add(q.Y, q.X));
    fe C = fe_mul(fe_mul(p.T, q.T), d2);
    fe D = fe_mul(p.Z, q.Z);
    D = fe_add(D, D);
    fe E = fe_sub(B, A), F = fe_sub(D, C), G = fe_add(D, C), H = fe_add(B, A);
    ge r;
    r.X = fe_mul(E, F);
    r.Y = fe_mul(G, H);
    r.T = fe_mul(E, H);
    r.Z = fe_mul(F, G);
    return r;
}

// Table entry: affine point as (y+x, y-x, 2d*x*y), 8 limbs each, ESZ ints in all. 24 ints
// (96 bytes) is exactly three 32-byte memory sectors.
#define ESZ 24

__device__ __forceinline__ void load_entry(const int* q, fe &ypx, fe &ymx, fe &xy2d) {
    const uint4* q4 = (const uint4*)q;
    #pragma unroll
    for (int j = 0; j < 2; j++) {
        uint4 a = q4[j], b = q4[2 + j], c = q4[4 + j];
        ypx.v[4 * j] = a.x; ypx.v[4 * j + 1] = a.y; ypx.v[4 * j + 2] = a.z; ypx.v[4 * j + 3] = a.w;
        ymx.v[4 * j] = b.x; ymx.v[4 * j + 1] = b.y; ymx.v[4 * j + 2] = b.z; ymx.v[4 * j + 3] = b.w;
        xy2d.v[4 * j] = c.x; xy2d.v[4 * j + 1] = c.y; xy2d.v[4 * j + 2] = c.z; xy2d.v[4 * j + 3] = c.w;
    }
}

// Mixed addition with a table entry. If m is all ones the entry is negated: (y+x) and
// (y-x) swap, and so do F and G, which is the same as negating 2d*x*y.
// LAST skips T, which only a following addition would need. NEED_X = 0 also skips X.
// Inlined: about 13% faster than a separate function on an RTX 5090 with this field code.
template <int LAST, int NEED_X>
__device__ __forceinline__ void ge_madd(ge &p, const int* q, u32 m) {
    fe ypx, ymx, xy2d;
    load_entry(q, ypx, ymx, xy2d);
    fe_cswap(ypx, ymx, m);
    fe A = fe_mul(fe_add(p.Y, p.X), ypx);
    fe B = fe_mul(fe_sub(p.Y, p.X), ymx);
    fe C = fe_mul(xy2d, p.T);
    fe D = fe_add(p.Z, p.Z);
    fe E = fe_sub(A, B), F = fe_sub(D, C), G = fe_add(D, C), H = fe_add(A, B);
    fe_cswap(F, G, m);
    if (NEED_X) p.X = fe_mul(E, F);
    p.Y = fe_mul(G, H);
    p.Z = fe_mul(F, G);
    if (!LAST) p.T = fe_mul(E, H);
}

// The same addition when p is the identity: one multiplication instead of seven.
// Gives (4x, 4y, 4, 4xy).
__device__ __forceinline__ ge ge_from_table(const int* q, u32 m) {
    fe a, b, xy2d;
    load_entry(q, a, b, xy2d);
    fe_cswap(a, b, m);
    fe E = fe_sub(a, b), H = fe_add(a, b);   // 2x, 2y
    ge r;
    r.X = fe_add(E, E);
    r.Y = fe_add(H, H);
    r.Z = fe_zero(); r.Z.v[0] = 4;
    r.T = fe_mul(E, H);
    return r;
}

__device__ void store_point(int* dst, const ge &p, const fe &d2) {
    fe zi = fe_invert(p.Z);
    fe x = fe_mul(p.X, zi);
    fe y = fe_mul(p.Y, zi);
    fe ypx = fe_canon(fe_add(y, x)), ymx = fe_canon(fe_sub(y, x));
    fe xy2d = fe_canon(fe_mul(fe_mul(x, y), d2));
    for (int j = 0; j < 8; j++) { dst[j] = ypx.v[j]; dst[8 + j] = ymx.v[j]; dst[16 + j] = xy2d.v[j]; }
    for (int j = 24; j < ESZ; j++) dst[j] = 0;
}

// table[i][j] = j * 2^(WBITS*i) * B for j = 0..HALF; j = 0 is the identity (1, 1, 0).
// One thread per entry, so that large windows build quickly.
extern "C" __global__ void build_table(int* table, const u8* consts) {
    u32 id = blockIdx.x * blockDim.x + threadIdx.x;
    if (id >= (u32)NWIN * ENT) return;
    int i = id / ENT, j = id % ENT;
    int* dst = table + (u64)id * ESZ;
    if (j == 0) {
        for (int k = 0; k < ESZ; k++) dst[k] = 0;
        dst[0] = 1; dst[8] = 1;
        return;
    }
    fe d2 = fe_frombytes(consts + 64);
    ge b;
    b.X = fe_frombytes(consts); b.Y = fe_frombytes(consts + 32);
    b.Z = fe_one(); b.T = fe_mul(b.X, b.Y);
    ge acc = b;                                       // double-and-add: j * B
    for (int s = 30 - __clz(j); s >= 0; s--) {
        acc = ge_add(acc, acc, d2);
        if ((j >> s) & 1) acc = ge_add(acc, b, d2);
    }
    for (int s = 0; s < WBITS * i; s++) acc = ge_add(acc, acc, d2);
    store_point(dst, acc, d2);
}

// Clamped SHA-512(seed) * B using the signed-digit table. h0..h3 are the first four
// (big-endian) words of the hash. The scalar is shifted down one window at a time, which
// keeps everything in registers. T is never valid in the result; X only if NEED_X.
template <int NEED_X>
__device__ __forceinline__ ge scalarmult_base(u64 h0, u64 h1, u64 h2, u64 h3, const int* table) {
    u64 a0 = bswap64(h0) & ~7ULL, a1 = bswap64(h1), a2 = bswap64(h2);
    u64 a3 = (bswap64(h3) & 0x7fffffffffffffffULL) | 0x4000000000000000ULL;
    int carry = 0, neg, ad;
    ge P;
    // Next signed digit in [-HALF, HALF). The top window never overflows: the scalar is
    // below 2^255 and NWIN * WBITS >= 256 (see `windows` in gpu.rs), so it has at most
    // WBITS - 1 bits, and its digit plus carry is at most HALF.
    #define NEXT_DIGIT() { \
        int e = (int)(a0 & ((1ULL << WBITS) - 1)) + carry; \
        carry = (e + HALF) >> WBITS; e -= carry << WBITS; \
        a0 = (a0 >> WBITS) | (a1 << (64 - WBITS)); \
        a1 = (a1 >> WBITS) | (a2 << (64 - WBITS)); \
        a2 = (a2 >> WBITS) | (a3 << (64 - WBITS)); \
        a3 >>= WBITS; \
        neg = e < 0; ad = neg ? -e : e; }
    NEXT_DIGIT();
    P = ge_from_table(table + ad * ESZ, -neg);
    #pragma unroll 1
    for (int i = 1; i < NWIN - 1; i++) {
        NEXT_DIGIT();
        ge_madd<0, 1>(P, table + ((u64)i * ENT + ad) * ESZ, -neg);
    }
    // Last window: no recoding
    ad = (int)a0 + carry;
    ge_madd<1, NEED_X>(P, table + ((u64)(NWIN - 1) * ENT + ad) * ESZ, 0);
    #undef NEXT_DIGIT
    return P;
}

// ---------------- Key derivation and address ----------------
// Derives BATCH public keys and their address bits. seed(k, m) gives the four big-endian
// message words of seed k; use(k, A) gets the address of key k (in reverse order). The
// expensive field inversion is shared across the batch (Montgomery's trick): invert the
// product of all Z values once, then peel off each individual inverse with two
// multiplications. Everything else stays in registers.
template <class Seed, class Use>
__device__ __forceinline__ void derive_addresses(Seed seed, const int* table, Use use) {
    fe X[MAX_BATCH], Y[MAX_BATCH], Z[MAX_BATCH], pre[MAX_BATCH];
    fe prod;
    #pragma unroll 1
    for (int k = 0; k < BATCH; k++) {
        u64 m[4], h[8];
        seed(k, m);
        sha512_words(m[0], m[1], m[2], m[3], IV512, h);
        ge P = scalarmult_base<1>(h[0], h[1], h[2], h[3], table);
        X[k] = P.X; Y[k] = P.Y; Z[k] = P.Z;
        prod = k ? fe_mul(prod, P.Z) : P.Z;
        pre[k] = prod;
    }
    fe inv = fe_invert(prod);
    #pragma unroll 1
    for (int k = BATCH - 1; k >= 0; k--) {
        fe zi = inv;
        if (k > 0) {
            zi = fe_mul(inv, pre[k - 1]);
            inv = fe_mul(inv, Z[k]);
        }
        fe y = fe_canon(fe_mul(Y[k], zi));
        u32 sign = fe_canon(fe_mul(X[k], zi)).v[0] & 1;   // only the parity of x is needed
        u64 A[AWORDS];
        A[0] = bswap64((u64)y.v[0] | ((u64)y.v[1] << 32));
        A[1] = bswap64((u64)y.v[2] | ((u64)y.v[3] << 32));
        A[2] = bswap64((u64)y.v[4] | ((u64)y.v[5] << 32));
        A[3] = bswap64((u64)y.v[6] | ((u64)(y.v[7] | (sign << 31)) << 32));
        u64 h[8];
        sha512_words(A[0], A[1], A[2], A[3], IV256, h);   // SHA-512/256: checksum is the end of word 3
        A[4] = (u64)(u32)h[3] << 32;
        A[5] = 0;
        use(k, A);
    }
}

// Fast path for prefix searches: only the first 8 bytes of each public key, as big-endian
// numbers. The seeds are p0 | p1 | p2 | (first + k), each little-endian. Skipping x saves
// its multiplications. Per key only Z and W = Y * (product of the earlier Z values) are
// kept: then y = W / (product up to this Z), so one inverse serves the whole batch with
// the same four multiplications per key as the usual method and a third less storage.
__device__ __forceinline__ void derive_prefixes(u64 p0, u64 p1, u64 p2, u64 first, const int* table, u64* key) {
    fe W[MAX_BATCH], Z[MAX_BATCH];
    u64 m0 = bswap64(p0), m1 = bswap64(p1), m2 = bswap64(p2);
    fe prod;
    #pragma unroll 1
    for (int k = 0; k < BATCH; k++) {
        u64 h[8];
        sha512_words(m0, m1, m2, bswap64(first + k), IV512, h);
        ge P = scalarmult_base<0>(h[0], h[1], h[2], h[3], table);
        Z[k] = P.Z;
        if (k) {
            W[k] = fe_mul(P.Y, prod);
            prod = fe_mul(prod, P.Z);
        } else {
            W[k] = P.Y;
            prod = P.Z;
        }
    }
    fe inv = fe_invert(prod);   // 1 / (Z[0] * ... * Z[k]) at step k below
    #pragma unroll 1
    for (int k = BATCH - 1; k >= 0; k--) {
        key[k] = fe_prefix(fe_mul(W[k], inv));
        if (k) inv = fe_mul(inv, Z[k]);
    }
}

// Patterns anywhere or at the end of the address. Matches the whole address on the GPU,
// checksum included, so every hit is exact.
extern "C" __global__ void search(
    const int* __restrict__ table, u64 p0, u64 p1, u64 p2,
    const u64* __restrict__ tgt, u32 cfg, u32 iters, u64* out)
{
    int nt = cfg & 0xffff;
    int flags = (cfg >> 16) & 15;
    u64 gid = (u64)blockIdx.x * blockDim.x + threadIdx.x;
    u64 m0 = bswap64(p0), m1 = bswap64(p1), m2 = bswap64(p2);

    // iters is always a multiple of BATCH (enforced on the host)
    for (u32 it = 0; it < iters; it += BATCH) {
        u64 first = gid * (u64)iters + it;
        derive_addresses(
            [&](int k, u64* m) { m[0] = m0; m[1] = m1; m[2] = m2; m[3] = bswap64(first + k); },
            table,
            [&](int k, const u64* A) {
                if (matches(A, tgt, nt, flags)) {
                    u64 pos = atomicAdd(&out[0], 1ULL);
                    if (pos < MAXR) out[1 + pos] = first + k;
                }
            });
    }
}

// Patterns at the start of the address: compare the first bits of each public key with
// (mask, value) pairs. Patterns longer than 12 characters are cut to 60 bits here and
// checked in full on the CPU.
// At most 128 registers, so that four blocks fit on each SM (about 1 percent faster than three)
extern "C" __global__ void __launch_bounds__(128, 4) search_prefix(
    const int* __restrict__ table, u64 p0, u64 p1, u64 p2,
    const u64* __restrict__ pairs, u32 nt, u32 iters, u64* out)
{
    u64 gid = (u64)blockIdx.x * blockDim.x + threadIdx.x;
    // iters is always a multiple of BATCH (enforced on the host)
    for (u32 it = 0; it < iters; it += BATCH) {
        u64 first = gid * (u64)iters + it;
        u64 key[MAX_BATCH];
        derive_prefixes(p0, p1, p2, first, table, key);
        for (int k = 0; k < BATCH; k++) {
            for (u32 t = 0; t < nt; t++) {
                if ((key[k] & pairs[2 * t]) == pairs[2 * t + 1]) {
                    u64 pos = atomicAdd(&out[0], 1ULL);
                    if (pos < MAXR) out[1 + pos] = first + k;
                    break;
                }
            }
        }
    }
}

// Word-list search, also used for look-alike spellings: look the first bits of each public key up in a hash table of target
// prefixes. The first 5*K characters of an address are exactly the first 5*K bits of the
// public key, so no address string is needed. shift = 64 - 5*K.
// At most 128 registers, so that four blocks fit on each SM (about 1 percent faster than three)
extern "C" __global__ void __launch_bounds__(128, 4) search_words(
    const int* __restrict__ table, u64 p0, u64 p1, u64 p2,
    const u64* __restrict__ ht, u32 ht_bits, u32 shift, u32 iters, u64* out)
{
    u64 gid = (u64)blockIdx.x * blockDim.x + threadIdx.x;

    // iters is always a multiple of BATCH (enforced on the host)
    for (u32 it = 0; it < iters; it += BATCH) {
        u64 first = gid * (u64)iters + it;
        u64 pre[MAX_BATCH];
        derive_prefixes(p0, p1, p2, first, table, pre);
        for (int k = 0; k < BATCH; k++) {
            if (in_table(ht, ht_bits, pre[k] >> shift)) {
                u64 pos = atomicAdd(&out[0], 1ULL);
                if (pos < MAXR) out[1 + pos] = first + k;
            }
        }
    }
}

// Full-path check: public key (32 bytes) and address (58 characters) of each seed, through
// the same derivation as the search kernel
extern "C" __global__ void selftest(const int* table, const u8* seeds, u8* out, u32 n) {
    u32 tid = blockIdx.x * blockDim.x + threadIdx.x;
    u32 base = tid * BATCH;
    if (base >= n) return;
    derive_addresses(
        [&](int k, u64* m) {
            u32 i = base + k;
            if (i >= n) i = base; // padding for a partial last batch; result is discarded
            for (int w = 0; w < 4; w++) {
                u64 v = 0;
                for (int j = 0; j < 8; j++) v = (v << 8) | seeds[i * 32 + w * 8 + j];
                m[w] = v;
            }
        },
        table,
        [&](int k, const u64* A) {
            u32 i = base + k;
            if (i >= n) return;
            u8* o = out + i * 90;
            for (int j = 0; j < 32; j++) o[j] = (u8)(A[j >> 3] >> (56 - 8 * (j & 7)));
            for (int j = 0; j < 58; j++) o[32 + j] = (u8)B32[addr_bits(A, 5 * j) >> 59];
        });
}

// Fast-path check: thread t returns the key prefixes of seeds p0 | p1 | p2 | (base + t * BATCH + k)
extern "C" __global__ void selftest_prefix(const int* table, u64 p0, u64 p1, u64 p2, u64 base, u64* out) {
    u32 tid = blockIdx.x * blockDim.x + threadIdx.x;
    u64 key[MAX_BATCH];
    derive_prefixes(p0, p1, p2, base + (u64)tid * BATCH, table, key);
    for (int k = 0; k < BATCH; k++) out[tid * BATCH + k] = key[k];
}

// Matcher check (--check): whether address i (AWORDS words) matches pattern i with flags[i]
extern "C" __global__ void match_test(const u64* addrs, const u64* tgt, const u32* flags, u8* out, u32 n) {
    u32 i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i >= n) return;
    u64 A[AWORDS];
    for (int j = 0; j < AWORDS; j++) A[j] = addrs[i * AWORDS + j];
    out[i] = matches(A, tgt + (u64)i * TGT_WORDS, 1, flags[i]);
}

// Field arithmetic check (--check): for each pair (a, b) of 8-limb values, writes
// a*b, a^2, a+b, a-b, canonical a and 1/a, 8 limbs each
extern "C" __global__ void fe_test(const u32* in, u32* out, u32 n) {
    u32 i = blockIdx.x * blockDim.x + threadIdx.x;
    if (i >= n) return;
    fe a, b;
    for (int j = 0; j < 8; j++) { a.v[j] = in[16 * i + j]; b.v[j] = in[16 * i + 8 + j]; }
    fe r[6] = { fe_mul(a, b), fe_sq(a), fe_add(a, b), fe_sub(a, b), fe_canon(a), fe_invert(a) };
    for (int k = 0; k < 6; k++)
        for (int j = 0; j < 8; j++) out[48 * i + 8 * k + j] = r[k].v[j];
}
