// Searches for Falcon-1024 addresses. The code in `common.cu` comes first, and `falcon.rs` does the
// same on the CPU, with more explanations.
//
// A launch makes one attempt at a key for each of its seeds, in four steps. Each step has its
// own kernel and passes on a list of the seeds that are still in the race, so that no thread
// waits for work that only others have:
//   falcon_draw     draws two polynomials from the seed       half of them are short enough
//   falcon_norm     checks a second length                    1 in 8 passes
//   falcon_public   computes the public key                   nearly all have one
//   falcon_search   hashes it to the address and compares that with the patterns
// Lists hold their length, followed by the seeds' numbers.

#define LOGN 10
#define N (1 << LOGN)
#define Q 12289
// Largest squared length, and the limit for coefficients: MAX_NORM and COEFFICIENT_LIMIT in falcon.rs
#define MAX_NORM 16822.4121f
#define COEFFICIENT_LIMIT 16
// Rounds of SHAKE256 are used two at a time: DRAWS and RATE in falcon.rs
#define DRAWS 122
#define RATE 17
// 32-bit words per seed in the buffer for polynomials: first f and g with 8 bits per
// coefficient, then the public key with 16
#define POLY_WORDS 512

// GAUSS in falcon.rs
__constant__ u64 GAUSS[16] = {
    1283868770400643928ULL, 6416574995475331444ULL, 4078260278032692663ULL, 2353523259288686585ULL,
    1227179971273316331ULL, 575931623374121527ULL, 242543240509105209ULL, 91437049221049666ULL,
    30799446349977173ULL, 9255276791179340ULL, 2478152334826140ULL, 590642893610164ULL,
    125206034929641ULL, 23590435911403ULL, 3948334035941ULL, 586753615614ULL
};

__constant__ u64 ROUND_CONSTANTS[24] = {
    0x0000000000000001ULL, 0x0000000000008082ULL, 0x800000000000808aULL, 0x8000000080008000ULL,
    0x000000000000808bULL, 0x0000000080000001ULL, 0x8000000080008081ULL, 0x8000000000008009ULL,
    0x000000000000008aULL, 0x0000000000000088ULL, 0x0000000080008009ULL, 0x000000008000000aULL,
    0x000000008000808bULL, 0x800000000000008bULL, 0x8000000000008089ULL, 0x8000000000008003ULL,
    0x8000000000008002ULL, 0x8000000000000080ULL, 0x000000000000800aULL, 0x800000008000000aULL,
    0x8000000080008081ULL, 0x8000000000008080ULL, 0x0000000080000001ULL, 0x8000000080008008ULL
};

__device__ __forceinline__ void append(u32* list, u32 item) { list[1 + atomicAdd(list, 1u)] = item; }

// One block of SHA-512. Overwrites w.
__device__ __forceinline__ void sha512_block(u64* state, u64* w) {
    u64 a = state[0], b = state[1], c = state[2], d = state[3], e = state[4], f = state[5], g = state[6], h = state[7];
    #pragma unroll
    for (int i = 0; i < 80; i++) {
        if (i >= 16) {
            u64 x = w[(i + 1) & 15], y = w[(i + 14) & 15];
            w[i & 15] += (rotr64(x, 1) ^ rotr64(x, 8) ^ (x >> 7)) + w[(i + 9) & 15]
                       + (rotr64(y, 19) ^ rotr64(y, 61) ^ (y >> 6));
        }
        u64 t1 = h + (rotr64(e, 14) ^ rotr64(e, 18) ^ rotr64(e, 41)) + ((e & f) ^ (~e & g)) + K512[i] + w[i & 15];
        u64 t2 = (rotr64(a, 28) ^ rotr64(a, 34) ^ rotr64(a, 39)) + ((a & b) ^ (a & c) ^ (b & c));
        h = g; g = f; f = e; e = d + t1; d = c; c = b; b = a; a = t1 + t2;
    }
    state[0] += a; state[1] += b; state[2] += c; state[3] += d;
    state[4] += e; state[5] += f; state[6] += g; state[7] += h;
}

// ---------------- Step 1: polynomials ----------------
__device__ __forceinline__ u64 rotl64(u64 x, int n) { return n ? (x << n) | (x >> (64 - n)) : x; }

__device__ __forceinline__ void keccak(u64* s) {
    #pragma unroll 1
    for (int round = 0; round < 24; round++) {
        u64 c[5], d[5], b[25];
        #pragma unroll
        for (int x = 0; x < 5; x++) c[x] = s[x] ^ s[x + 5] ^ s[x + 10] ^ s[x + 15] ^ s[x + 20];
        #pragma unroll
        for (int x = 0; x < 5; x++) d[x] = c[(x + 4) % 5] ^ rotl64(c[(x + 1) % 5], 1);
        // Rotate each word and move it to its new place
        #define PLACE(from, turn, to) b[to] = rotl64(s[from] ^ d[from % 5], turn);
        PLACE(0, 0, 0)    PLACE(1, 1, 10)   PLACE(2, 62, 20)  PLACE(3, 28, 5)   PLACE(4, 27, 15)
        PLACE(5, 36, 16)  PLACE(6, 44, 1)   PLACE(7, 6, 11)   PLACE(8, 55, 21)  PLACE(9, 20, 6)
        PLACE(10, 3, 7)   PLACE(11, 10, 17) PLACE(12, 43, 2)  PLACE(13, 25, 12) PLACE(14, 39, 22)
        PLACE(15, 41, 23) PLACE(16, 45, 8)  PLACE(17, 15, 18) PLACE(18, 21, 3)  PLACE(19, 8, 13)
        PLACE(20, 18, 14) PLACE(21, 2, 24)  PLACE(22, 61, 9)  PLACE(23, 56, 19) PLACE(24, 14, 4)
        #undef PLACE
        #pragma unroll
        for (int y = 0; y < 25; y += 5) {
            #pragma unroll
            for (int x = 0; x < 5; x++) s[y + x] = b[y + x] ^ (~b[y + (x + 1) % 5] & b[y + (x + 2) % 5]);
        }
        s[0] ^= ROUND_CONSTANTS[round];
    }
}

// Two polynomials while they are being drawn
struct Drawn {
    u32* words;   // where they go
    u32 word;     // coefficients that do not fill a word yet
    u32 count;    // coefficients so far
    u32 odd;      // whether their sum is odd, for the current polynomial
    u32 length;   // sum of their squares, or far too much if one is too large
};

// Turn two random numbers into the next coefficient. The sum of a polynomial has to be odd, so
// its last coefficient is dropped, to be drawn again, until it is.
__device__ __forceinline__ void draw(Drawn &d, u64 a, u64 b) {
    if (d.count == 2 * N) return;
    b &= ~(1ULL << 63);
    int v = 1;
    #pragma unroll
    for (int k = 1; k < 16; k++) v += b < GAUSS[k];
    if ((a & ~(1ULL << 63)) < GAUSS[0]) v = 0;

    bool last = (d.count & (N - 1)) == N - 1;
    u32 odd = d.odd ^ (v & 1);
    if (last && !odd) return;
    d.odd = last ? 0 : odd;
    d.length += v == COEFFICIENT_LIMIT ? 1 << 20 : v * v;
    if ((long long)a < 0) v = -v;
    d.word = (d.word >> 8) | ((u32)v << 24);
    if ((d.count & 3) == 3) d.words[d.count >> 2] = d.word;
    d.count++;
}

extern "C" __global__ void falcon_draw(u64 p0, u64 p1, u64 p2, u32* polys, u32* passed) {
    u32 id = blockIdx.x * blockDim.x + threadIdx.x;

    // Seed: SHA-512/256("PQK" "f1" p0 p1 p2 id)
    u64 e0 = bswap64(p0), e1 = bswap64(p1), e2 = bswap64(p2), e3 = bswap64((u64)id);
    u64 w[16], h[8];
    w[0] = 0x50514b6631000000ULL | (e0 >> 40);
    w[1] = (e0 << 24) | (e1 >> 40);
    w[2] = (e1 << 24) | (e2 >> 40);
    w[3] = (e2 << 24) | (e3 >> 40);
    w[4] = (e3 << 24) | 0x800000;
    #pragma unroll
    for (int i = 5; i < 15; i++) w[i] = 0;
    w[15] = 8 * (5 + 32);
    #pragma unroll
    for (int i = 0; i < 8; i++) h[i] = IV256[i];
    sha512_block(h, w);

    u64 s[25];
    #pragma unroll
    for (int i = 0; i < 25; i++) s[i] = i < 4 ? bswap64(h[i]) : 0;
    s[4] = 0x1f;
    s[16] = 1ULL << 63;

    Drawn d = { polys + (u64)id * POLY_WORDS, 0, 0, 0, 0 };
    #pragma unroll 1
    for (int i = 0; i < DRAWS && d.count < 2 * N; i++) {
        keccak(s);
        #pragma unroll
        for (int k = 0; k + 1 < RATE; k += 2) draw(d, s[k], s[k + 1]);
        u64 left = s[RATE - 1];
        keccak(s);
        draw(d, left, s[0]);
        #pragma unroll
        for (int k = 1; k < RATE; k += 2) draw(d, s[k], s[k + 1]);
    }
    if (d.count == 2 * N && (float)d.length < MAX_NORM) append(passed, id);
}

// ---------------- Step 2: second length ----------------
// The threads of a block work on one seed together, and then on the next one that is theirs.
// Both transforms take LOGN rounds of N / 2 pairs. In round `r` the pairs are N >> (r + 1) apart.
#define FOR_MINE(i, n) for (u32 i = threadIdx.x; i < (n); i += blockDim.x)

__device__ __forceinline__ float coefficient(u32 word, int i) { return (float)(int)(signed char)(word >> (8 * i)); }

extern "C" __global__ void falcon_norm(const u32* polys, const float2* __restrict__ circle, const u32* list, u32* passed) {
    __shared__ float2 z[N];
    u32 length = list[0];
    for (u32 k = blockIdx.x; k < length; k += gridDim.x) {
        u32 id = list[1 + k];
        const u32* p = polys + (u64)id * POLY_WORDS;
        FOR_MINE(i, N / 4) {
            u32 f = p[i], g = p[N / 4 + i];
            #pragma unroll
            for (int j = 0; j < 4; j++) z[4 * i + j] = make_float2(coefficient(f, j), coefficient(g, j));
        }
        __syncthreads();
        #pragma unroll 1
        for (int shift = LOGN - 1; shift >= 0; shift--) {
            FOR_MINE(pair, N / 2) {
                u32 group = pair >> shift, i = pair + (group << shift), j = i + (1u << shift);
                float2 c = circle[(N >> (shift + 1)) + group], a = z[i], b = z[j];
                float u = b.x * c.x - b.y * c.y, v = b.x * c.y + b.y * c.x;
                z[i] = make_float2(a.x + u, a.y + v);
                z[j] = make_float2(a.x - u, a.y - v);
            }
            __syncthreads();
        }
        float sum = 0;
        FOR_MINE(i, N / 2) {
            float2 a = z[i], b = z[N - 1 - i];
            sum += 1.0f / (a.x * a.x + a.y * a.y + b.x * b.x + b.y * b.y);
        }
        __syncthreads();
        z[threadIdx.x].x = sum;
        __syncthreads();
        if (threadIdx.x == 0) {
            for (u32 i = 1; i < blockDim.x; i++) sum += z[i].x;
            if (sum * (4.0f * Q * Q / N) < MAX_NORM) append(passed, id);
        }
        __syncthreads();
    }
}

// ---------------- Step 3: public key ----------------
__device__ __forceinline__ u32 mul_q(u32 a, u32 b) { return a * b % Q; }
__device__ __forceinline__ u32 add_q(u32 a, u32 b) { u32 r = a + b; return r >= Q ? r - Q : r; }

__device__ void ntt(u32* a, const u32* __restrict__ roots) {
    #pragma unroll 1
    for (int shift = LOGN - 1; shift >= 0; shift--) {
        FOR_MINE(pair, N / 2) {
            u32 group = pair >> shift, i = pair + (group << shift), j = i + (1u << shift);
            u32 x = a[i], y = mul_q(a[j], roots[(N >> (shift + 1)) + group]);
            a[i] = add_q(x, y);
            a[j] = add_q(x, Q - y);
        }
        __syncthreads();
    }
}

__device__ void inverse_ntt(u32* a, const u32* __restrict__ roots) {
    #pragma unroll 1
    for (int shift = 0; shift < LOGN; shift++) {
        FOR_MINE(pair, N / 2) {
            u32 group = pair >> shift, i = pair + (group << shift), j = i + (1u << shift);
            u32 x = a[i], y = a[j];
            a[i] = add_q(x, y);
            a[j] = mul_q(x + Q - y, roots[(N >> (shift + 1)) + group]);
        }
        __syncthreads();
    }
}

// roots: ROOTS in falcon.rs, first those for ntt, then those for inverse_ntt
extern "C" __global__ void falcon_public(u32* polys, const u32* __restrict__ roots, const u32* list, u32* passed) {
    __shared__ u32 f[N], g[N];
    __shared__ u32 none;
    u32 length = list[0];
    for (u32 k = blockIdx.x; k < length; k += gridDim.x) {
        u32 id = list[1 + k];
        u32* p = polys + (u64)id * POLY_WORDS;
        FOR_MINE(i, N) {
            f[i] = (Q + (int)(signed char)(p[i >> 2] >> (8 * (i & 3)))) % Q;
            g[i] = (Q + (int)(signed char)(p[(N + i) >> 2] >> (8 * (i & 3)))) % Q;
        }
        none = 0;
        __syncthreads();
        ntt(f, roots);
        ntt(g, roots);
        FOR_MINE(i, N) {
            u32 a = f[i], inverse = 1;
            if (a == 0) none = 1;
            #pragma unroll 1
            for (u32 bits = Q - 2; bits; bits >>= 1) {
                if (bits & 1) inverse = mul_q(inverse, a);
                a = mul_q(a, a);
            }
            // 1 / N, for the inverse transform, is Q - (Q - 1) / N
            g[i] = mul_q(mul_q(g[i], inverse), Q - (Q - 1) / N);
        }
        __syncthreads();
        inverse_ntt(g, roots + N);
        FOR_MINE(i, N / 2) p[i] = g[2 * i] | (g[2 * i + 1] << 16);
        if (threadIdx.x == 0 && !none) append(passed, id);
        __syncthreads();
    }
}

// ---------------- Step 4: address ----------------
// Is this the encoding of a point on the Ed25519 curve? The point's x solves x^2 = u / v with
// u = y^2 - 1 and v = d y^2 + 1. There is a solution if u v is a square or 0, and then its power
// (p - 1) / 2 = 2^254 - 10 is 1 or 0, and otherwise -1.
__device__ __noinline__ bool on_curve(const u64* A) {
    fe d = { { 0x135978a3u, 0x75eb4dcau, 0x4141d8abu, 0x00700a4du, 0x7779e898u, 0x8cc74079u, 0x2b6ffe73u, 0x52036ceeu } };
    fe y;
    #pragma unroll
    for (int i = 0; i < 4; i++) {
        u64 w = bswap64(A[i]);
        y.v[2 * i] = (u32)w;
        y.v[2 * i + 1] = (u32)(w >> 32);
    }
    y.v[7] &= 0x7fffffffu;   // without the sign of x
    fe y2 = fe_sq(y);
    fe z = fe_mul(fe_sub(y2, fe_one()), fe_add(fe_mul(d, y2), fe_one()));

    // z^(2^n - 1) for n = 1, 3, 7, 15, 31, 62, 125, 250
    fe t = z;
    int n = 1;
    #pragma unroll 1
    for (int bit = 6; bit >= 0; bit--) {
        t = fe_mul(fe_sqn(t, n), t);
        n *= 2;
        if ((250 >> bit) & 1) { t = fe_mul(fe_sq(t), z); n++; }
    }
    fe z2 = fe_sq(z);
    t = fe_mul(fe_sqn(t, 4), fe_mul(fe_sq(z2), z2));   // 16 (2^250 - 1) + 6
    return fe_canon(t).v[0] <= 1;
}

// Word i of the message "PQA" "f1" salt key that is hashed for the address, padding included.
// The key is a byte with LOGN, then 14 bits for each coefficient. Together they start after 56 bits.
__device__ __forceinline__ u64 message_word(const unsigned short* __restrict__ h, u32 salt, int i) {
    if (i == 0) return 0x5051416631000a00ULL | ((u64)salt << 16) | (h[0] >> 6);
    if (i > 224) return i == 239 ? 8 * (6 + 1793) : 0;
    int bit = 64 * i - 56, first = bit / 14, skip = bit % 14;
    h += first;
    u64 high = ((u64)h[0] << 42) | ((u64)h[1] << 28) | ((u32)h[2] << 14) | h[3];
    if (i == 224) return (high << 8) | 0x80;
    return (high << (8 + skip)) | ((((u32)h[4] << 14) | h[5]) >> (20 - skip));
}

// The address of a public key as bits (see AWORDS). Returns its salt, or 256 if there is none.
__device__ __forceinline__ u32 falcon_address(const unsigned short* __restrict__ h, u64* A) {
    u32 salt;
    #pragma unroll 1
    for (salt = 0; salt < 256; salt++) {
        u64 state[8];
        #pragma unroll
        for (int i = 0; i < 8; i++) state[i] = IV256[i];
        #pragma unroll 1
        for (int block = 0; block < 15; block++) {
            u64 w[16];
            #pragma unroll
            for (int i = 0; i < 16; i++) w[i] = message_word(h, salt, 16 * block + i);
            sha512_block(state, w);
        }
        #pragma unroll
        for (int i = 0; i < 4; i++) A[i] = state[i];
        if (!on_curve(A)) break;
    }
    u64 sum[8];
    sha512_words(A[0], A[1], A[2], A[3], IV256, sum);
    A[4] = (u64)(u32)sum[3] << 32;
    A[5] = 0;
    return salt;
}

// Compares with patterns like `search` in kernel.cu, or if ht_bits is not 0, with a table of
// phrases like `search_words`. `out` gets the places on the list that match, and `all` the address of every
// seed on it: its bits, then the seed and the salt.
extern "C" __global__ void falcon_search(
    const u32* polys, const u32* list, const u64* __restrict__ tgt, u32 cfg,
    const u64* __restrict__ ht, u32 ht_bits, u32 shift, u64* out, u64* all)
{
    u32 length = list[0];
    for (u32 k = blockIdx.x * blockDim.x + threadIdx.x; k < length; k += gridDim.x * blockDim.x) {
        u32 id = list[1 + k];
        u64 A[AWORDS];
        u32 salt = falcon_address((const unsigned short*)(polys + (u64)id * POLY_WORDS), A);
        u64* record = all + (u64)k * AWORDS;
        #pragma unroll
        for (int i = 0; i < AWORDS - 1; i++) record[i] = A[i];
        record[AWORDS - 1] = ((u64)id << 32) | salt;
        if (salt == 256) continue;
        bool hit = ht_bits ? in_table(ht, ht_bits, A[0] >> shift) : matches(A, tgt, cfg & 0xffff, (cfg >> 16) & 15);
        if (hit) {
            u64 pos = atomicAdd(&out[0], 1ULL);
            if (pos < MAXR) out[1 + pos] = k;
        }
    }
}
