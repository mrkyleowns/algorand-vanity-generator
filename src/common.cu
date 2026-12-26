// GPU code that both kinds of search use. `build.rs` puts it in front of the other files.

typedef unsigned long long u64;
typedef unsigned int u32;
typedef unsigned char u8;

#define MAXR 1024

__constant__ u64 K512[80] = { @K512@ };
__constant__ u64 IV512[8] = { @IV512@ };
__constant__ u64 IV256[8] = { @IV256@ };

// ---------------- SHA-512 of exactly 32 bytes ----------------
__device__ __forceinline__ u64 rotr64(u64 x, int n) { return (x >> n) | (x << (64 - n)); }

__device__ __forceinline__ u64 bswap64(u64 x) {
    x = ((x & 0x00ff00ff00ff00ffULL) << 8) | ((x >> 8) & 0x00ff00ff00ff00ffULL);
    x = ((x & 0x0000ffff0000ffffULL) << 16) | ((x >> 16) & 0x0000ffff0000ffffULL);
    return (x << 32) | (x >> 32);
}

// Message given as four big-endian words
__device__ void sha512_words(u64 m0, u64 m1, u64 m2, u64 m3, const u64* iv, u64* out) {
    u64 w[16];
    w[0] = m0; w[1] = m1; w[2] = m2; w[3] = m3;
    w[4] = 0x8000000000000000ULL;
    #pragma unroll
    for (int i = 5; i < 15; i++) w[i] = 0;
    w[15] = 256;

    u64 a = iv[0], b = iv[1], c = iv[2], d = iv[3], e = iv[4], f = iv[5], g = iv[6], h = iv[7];
    #pragma unroll
    for (int i = 0; i < 80; i++) {
        u64 wi;
        if (i < 16) {
            wi = w[i];
        } else {
            u64 x = w[(i + 1) & 15], y = w[(i + 14) & 15];
            u64 s0 = rotr64(x, 1) ^ rotr64(x, 8) ^ (x >> 7);
            u64 s1 = rotr64(y, 19) ^ rotr64(y, 61) ^ (y >> 6);
            wi = w[i & 15] + s0 + w[(i + 9) & 15] + s1;
            w[i & 15] = wi;
        }
        u64 S1 = rotr64(e, 14) ^ rotr64(e, 18) ^ rotr64(e, 41);
        u64 ch = (e & f) ^ (~e & g);
        u64 t1 = h + S1 + ch + K512[i] + wi;
        u64 S0 = rotr64(a, 28) ^ rotr64(a, 34) ^ rotr64(a, 39);
        u64 maj = (a & b) ^ (a & c) ^ (b & c);
        u64 t2 = S0 + maj;
        h = g; g = f; f = e; e = d + t1; d = c; c = b; b = a; a = t1 + t2;
    }
    out[0] = iv[0] + a; out[1] = iv[1] + b; out[2] = iv[2] + c; out[3] = iv[3] + d;
    out[4] = iv[4] + e; out[5] = iv[5] + f; out[6] = iv[6] + g; out[7] = iv[7] + h;
}

// ---------------- Field arithmetic mod p = 2^255-19 ----------------
// Eight 32-bit limbs, least significant first. Values are kept below 2^256 but not
// necessarily below p; fe_canon gives the unique value in [0, p). Products use the GPU's
// multiply-add-with-carry instructions, and 2^256 = 38 (mod p) folds the top half back in.
struct fe { u32 v[8]; };

__device__ __forceinline__ fe fe_zero() { fe r; for (int i = 0; i < 8; i++) r.v[i] = 0; return r; }
__device__ __forceinline__ fe fe_one() { fe r = fe_zero(); r.v[0] = 1; return r; }

__device__ __forceinline__ fe fe_add(const fe &a, const fe &b) {
    fe r;
    asm("{\n\t.reg .u32 c;\n\tadd.cc.u32 %0, %8, %16;\n\taddc.cc.u32 %1, %9, %17;\n\taddc.cc.u32 %2, %10, %18;\n\taddc.cc.u32 %3, %11, %19;\n\taddc.cc.u32 %4, %12, %20;\n\taddc.cc.u32 %5, %13, %21;\n\taddc.cc.u32 %6, %14, %22;\n\taddc.cc.u32 %7, %15, %23;\n\taddc.u32 c, 0, 0;\n\tmul.lo.u32 c, c, 38;\n\tadd.cc.u32 %0, %0, c;\n\taddc.cc.u32 %1, %1, 0;\n\taddc.cc.u32 %2, %2, 0;\n\taddc.cc.u32 %3, %3, 0;\n\taddc.cc.u32 %4, %4, 0;\n\taddc.cc.u32 %5, %5, 0;\n\taddc.cc.u32 %6, %6, 0;\n\taddc.cc.u32 %7, %7, 0;\n\taddc.u32 c, 0, 0;\n\tmad.lo.u32 %0, c, 38, %0;\n\t}"
        : "=&r"(r.v[0]), "=&r"(r.v[1]), "=&r"(r.v[2]), "=&r"(r.v[3]), "=&r"(r.v[4]), "=&r"(r.v[5]), "=&r"(r.v[6]), "=&r"(r.v[7])
        : "r"(a.v[0]), "r"(a.v[1]), "r"(a.v[2]), "r"(a.v[3]), "r"(a.v[4]), "r"(a.v[5]), "r"(a.v[6]), "r"(a.v[7]), "r"(b.v[0]), "r"(b.v[1]), "r"(b.v[2]), "r"(b.v[3]), "r"(b.v[4]), "r"(b.v[5]), "r"(b.v[6]), "r"(b.v[7]));
    return r;
}

__device__ __forceinline__ fe fe_sub(const fe &a, const fe &b) {
    fe r;
    asm("{\n\t.reg .u32 c;\n\tsub.cc.u32 %0, %8, %16;\n\tsubc.cc.u32 %1, %9, %17;\n\tsubc.cc.u32 %2, %10, %18;\n\tsubc.cc.u32 %3, %11, %19;\n\tsubc.cc.u32 %4, %12, %20;\n\tsubc.cc.u32 %5, %13, %21;\n\tsubc.cc.u32 %6, %14, %22;\n\tsubc.cc.u32 %7, %15, %23;\n\tsubc.u32 c, 0, 0;\n\tand.b32 c, c, 38;\n\tsub.cc.u32 %0, %0, c;\n\tsubc.cc.u32 %1, %1, 0;\n\tsubc.cc.u32 %2, %2, 0;\n\tsubc.cc.u32 %3, %3, 0;\n\tsubc.cc.u32 %4, %4, 0;\n\tsubc.cc.u32 %5, %5, 0;\n\tsubc.cc.u32 %6, %6, 0;\n\tsubc.cc.u32 %7, %7, 0;\n\tsubc.u32 c, 0, 0;\n\tand.b32 c, c, 38;\n\tsub.u32 %0, %0, c;\n\t}"
        : "=&r"(r.v[0]), "=&r"(r.v[1]), "=&r"(r.v[2]), "=&r"(r.v[3]), "=&r"(r.v[4]), "=&r"(r.v[5]), "=&r"(r.v[6]), "=&r"(r.v[7])
        : "r"(a.v[0]), "r"(a.v[1]), "r"(a.v[2]), "r"(a.v[3]), "r"(a.v[4]), "r"(a.v[5]), "r"(a.v[6]), "r"(a.v[7]), "r"(b.v[0]), "r"(b.v[1]), "r"(b.v[2]), "r"(b.v[3]), "r"(b.v[4]), "r"(b.v[5]), "r"(b.v[6]), "r"(b.v[7]));
    return r;
}

// Full 512-bit product, then the top half times 38 is added to the bottom half
__device__ fe fe_mul(const fe &a, const fe &b) {
    fe r;
    asm("{\n\t.reg .u32 t<16>, c;\n\tmul.lo.u32 t0, %8, %16;\n\tmul.lo.u32 t1, %8, %17;\n\tmul.lo.u32 t2, %8, %18;\n\tmul.lo.u32 t3, %8, %19;\n\tmul.lo.u32 t4, %8, %20;\n\tmul.lo.u32 t5, %8, %21;\n\tmul.lo.u32 t6, %8, %22;\n\tmul.lo.u32 t7, %8, %23;\n\tmad.hi.cc.u32 t1, %8, %16, t1;\n\tmadc.hi.cc.u32 t2, %8, %17, t2;\n\tmadc.hi.cc.u32 t3, %8, %18, t3;\n\tmadc.hi.cc.u32 t4, %8, %19, t4;\n\tmadc.hi.cc.u32 t5, %8, %20, t5;\n\tmadc.hi.cc.u32 t6, %8, %21, t6;\n\tmadc.hi.cc.u32 t7, %8, %22, t7;\n\tmadc.hi.u32 t8, %8, %23, 0;\n\tmad.lo.cc.u32 t1, %9, %16, t1;\n\tmadc.lo.cc.u32 t2, %9, %17, t2;\n\tmadc.lo.cc.u32 t3, %9, %18, t3;\n\tmadc.lo.cc.u32 t4, %9, %19, t4;\n\tmadc.lo.cc.u32 t5, %9, %20, t5;\n\tmadc.lo.cc.u32 t6, %9, %21, t6;\n\tmadc.lo.cc.u32 t7, %9, %22, t7;\n\tmadc.lo.cc.u32 t8, %9, %23, t8;\n\taddc.u32 t9, 0, 0;\n\tmad.hi.cc.u32 t2, %9, %16, t2;\n\tmadc.hi.cc.u32 t3, %9, %17, t3;\n\tmadc.hi.cc.u32 t4, %9, %18, t4;\n\tmadc.hi.cc.u32 t5, %9, %19, t5;\n\tmadc.hi.cc.u32 t6, %9, %20, t6;\n\tmadc.hi.cc.u32 t7, %9, %21, t7;\n\tmadc.hi.cc.u32 t8, %9, %22, t8;\n\tmadc.hi.u32 t9, %9, %23, t9;\n\tmad.lo.cc.u32 t2, %10, %16, t2;\n\tmadc.lo.cc.u32 t3, %10, %17, t3;\n\tmadc.lo.cc.u32 t4, %10, %18, t4;\n\tmadc.lo.cc.u32 t5, %10, %19, t5;\n\tmadc.lo.cc.u32 t6, %10, %20, t6;\n\tmadc.lo.cc.u32 t7, %10, %21, t7;\n\tmadc.lo.cc.u32 t8, %10, %22, t8;\n\tmadc.lo.cc.u32 t9, %10, %23, t9;\n\taddc.u32 t10, 0, 0;\n\tmad.hi.cc.u32 t3, %10, %16, t3;\n\tmadc.hi.cc.u32 t4, %10, %17, t4;\n\tmadc.hi.cc.u32 t5, %10, %18, t5;\n\tmadc.hi.cc.u32 t6, %10, %19, t6;\n\tmadc.hi.cc.u32 t7, %10, %20, t7;\n\tmadc.hi.cc.u32 t8, %10, %21, t8;\n\tmadc.hi.cc.u32 t9, %10, %22, t9;\n\tmadc.hi.u32 t10, %10, %23, t10;\n\tmad.lo.cc.u32 t3, %11, %16, t3;\n\tmadc.lo.cc.u32 t4, %11, %17, t4;\n\tmadc.lo.cc.u32 t5, %11, %18, t5;\n\tmadc.lo.cc.u32 t6, %11, %19, t6;\n\tmadc.lo.cc.u32 t7, %11, %20, t7;\n\tmadc.lo.cc.u32 t8, %11, %21, t8;\n\tmadc.lo.cc.u32 t9, %11, %22, t9;\n\tmadc.lo.cc.u32 t10, %11, %23, t10;\n\taddc.u32 t11, 0, 0;\n\tmad.hi.cc.u32 t4, %11, %16, t4;\n\tmadc.hi.cc.u32 t5, %11, %17, t5;\n\tmadc.hi.cc.u32 t6, %11, %18, t6;\n\tmadc.hi.cc.u32 t7, %11, %19, t7;\n\tmadc.hi.cc.u32 t8, %11, %20, t8;\n\tmadc.hi.cc.u32 t9, %11, %21, t9;\n\tmadc.hi.cc.u32 t10, %11, %22, t10;\n\tmadc.hi.u32 t11, %11, %23, t11;\n\tmad.lo.cc.u32 t4, %12, %16, t4;\n\tmadc.lo.cc.u32 t5, %12, %17, t5;\n\tmadc.lo.cc.u32 t6, %12, %18, t6;\n\tmadc.lo.cc.u32 t7, %12, %19, t7;\n\tmadc.lo.cc.u32 t8, %12, %20, t8;\n\tmadc.lo.cc.u32 t9, %12, %21, t9;\n\tmadc.lo.cc.u32 t10, %12, %22, t10;\n\tmadc.lo.cc.u32 t11, %12, %23, t11;\n\taddc.u32 t12, 0, 0;\n\tmad.hi.cc.u32 t5, %12, %16, t5;\n\tmadc.hi.cc.u32 t6, %12, %17, t6;\n\tmadc.hi.cc.u32 t7, %12, %18, t7;\n\tmadc.hi.cc.u32 t8, %12, %19, t8;\n\tmadc.hi.cc.u32 t9, %12, %20, t9;\n\tmadc.hi.cc.u32 t10, %12, %21, t10;\n\tmadc.hi.cc.u32 t11, %12, %22, t11;\n\tmadc.hi.u32 t12, %12, %23, t12;\n\tmad.lo.cc.u32 t5, %13, %16, t5;\n\tmadc.lo.cc.u32 t6, %13, %17, t6;\n\tmadc.lo.cc.u32 t7, %13, %18, t7;\n\tmadc.lo.cc.u32 t8, %13, %19, t8;\n\tmadc.lo.cc.u32 t9, %13, %20, t9;\n\tmadc.lo.cc.u32 t10, %13, %21, t10;\n\tmadc.lo.cc.u32 t11, %13, %22, t11;\n\tmadc.lo.cc.u32 t12, %13, %23, t12;\n\taddc.u32 t13, 0, 0;\n\tmad.hi.cc.u32 t6, %13, %16, t6;\n\tmadc.hi.cc.u32 t7, %13, %17, t7;\n\tmadc.hi.cc.u32 t8, %13, %18, t8;\n\tmadc.hi.cc.u32 t9, %13, %19, t9;\n\tmadc.hi.cc.u32 t10, %13, %20, t10;\n\tmadc.hi.cc.u32 t11, %13, %21, t11;\n\tmadc.hi.cc.u32 t12, %13, %22, t12;\n\tmadc.hi.u32 t13, %13, %23, t13;\n\tmad.lo.cc.u32 t6, %14, %16, t6;\n\tmadc.lo.cc.u32 t7, %14, %17, t7;\n\tmadc.lo.cc.u32 t8, %14, %18, t8;\n\tmadc.lo.cc.u32 t9, %14, %19, t9;\n\tmadc.lo.cc.u32 t10, %14, %20, t10;\n\tmadc.lo.cc.u32 t11, %14, %21, t11;\n\tmadc.lo.cc.u32 t12, %14, %22, t12;\n\tmadc.lo.cc.u32 t13, %14, %23, t13;\n\taddc.u32 t14, 0, 0;\n\tmad.hi.cc.u32 t7, %14, %16, t7;\n\tmadc.hi.cc.u32 t8, %14, %17, t8;\n\tmadc.hi.cc.u32 t9, %14, %18, t9;\n\tmadc.hi.cc.u32 t10, %14, %19, t10;\n\tmadc.hi.cc.u32 t11, %14, %20, t11;\n\tmadc.hi.cc.u32 t12, %14, %21, t12;\n\tmadc.hi.cc.u32 t13, %14, %22, t13;\n\tmadc.hi.u32 t14, %14, %23, t14;\n\tmad.lo.cc.u32 t7, %15, %16, t7;\n\tmadc.lo.cc.u32 t8, %15, %17, t8;\n\tmadc.lo.cc.u32 t9, %15, %18, t9;\n\tmadc.lo.cc.u32 t10, %15, %19, t10;\n\tmadc.lo.cc.u32 t11, %15, %20, t11;\n\tmadc.lo.cc.u32 t12, %15, %21, t12;\n\tmadc.lo.cc.u32 t13, %15, %22, t13;\n\tmadc.lo.cc.u32 t14, %15, %23, t14;\n\taddc.u32 t15, 0, 0;\n\tmad.hi.cc.u32 t8, %15, %16, t8;\n\tmadc.hi.cc.u32 t9, %15, %17, t9;\n\tmadc.hi.cc.u32 t10, %15, %18, t10;\n\tmadc.hi.cc.u32 t11, %15, %19, t11;\n\tmadc.hi.cc.u32 t12, %15, %20, t12;\n\tmadc.hi.cc.u32 t13, %15, %21, t13;\n\tmadc.hi.cc.u32 t14, %15, %22, t14;\n\tmadc.hi.u32 t15, %15, %23, t15;\n\tmad.lo.cc.u32 %0, t8, 38, t0;\n\tmadc.lo.cc.u32 %1, t9, 38, t1;\n\tmadc.lo.cc.u32 %2, t10, 38, t2;\n\tmadc.lo.cc.u32 %3, t11, 38, t3;\n\tmadc.lo.cc.u32 %4, t12, 38, t4;\n\tmadc.lo.cc.u32 %5, t13, 38, t5;\n\tmadc.lo.cc.u32 %6, t14, 38, t6;\n\tmadc.lo.cc.u32 %7, t15, 38, t7;\n\taddc.u32 c, 0, 0;\n\tmad.hi.cc.u32 %1, t8, 38, %1;\n\tmadc.hi.cc.u32 %2, t9, 38, %2;\n\tmadc.hi.cc.u32 %3, t10, 38, %3;\n\tmadc.hi.cc.u32 %4, t11, 38, %4;\n\tmadc.hi.cc.u32 %5, t12, 38, %5;\n\tmadc.hi.cc.u32 %6, t13, 38, %6;\n\tmadc.hi.cc.u32 %7, t14, 38, %7;\n\tmadc.hi.u32 c, t15, 38, c;\n\tmad.lo.cc.u32 %0, c, 38, %0;\n\taddc.cc.u32 %1, %1, 0;\n\taddc.cc.u32 %2, %2, 0;\n\taddc.cc.u32 %3, %3, 0;\n\taddc.cc.u32 %4, %4, 0;\n\taddc.cc.u32 %5, %5, 0;\n\taddc.cc.u32 %6, %6, 0;\n\taddc.cc.u32 %7, %7, 0;\n\taddc.u32 c, 0, 0;\n\tmad.lo.u32 %0, c, 38, %0;\n\t}"
        : "=r"(r.v[0]), "=r"(r.v[1]), "=r"(r.v[2]), "=r"(r.v[3]), "=r"(r.v[4]), "=r"(r.v[5]), "=r"(r.v[6]), "=r"(r.v[7])
        : "r"(a.v[0]), "r"(a.v[1]), "r"(a.v[2]), "r"(a.v[3]), "r"(a.v[4]), "r"(a.v[5]), "r"(a.v[6]), "r"(a.v[7]), "r"(b.v[0]), "r"(b.v[1]), "r"(b.v[2]), "r"(b.v[3]), "r"(b.v[4]), "r"(b.v[5]), "r"(b.v[6]), "r"(b.v[7]));
    return r;
}

// Squaring: each cross product is computed once and doubled
__device__ fe fe_sq(const fe &a) {
    fe r;
    asm("{\n\t.reg .u32 t<16>, c;\n\tmul.lo.u32 t1, %8, %9;\n\tmul.lo.u32 t2, %8, %10;\n\tmul.lo.u32 t3, %8, %11;\n\tmul.lo.u32 t4, %8, %12;\n\tmul.lo.u32 t5, %8, %13;\n\tmul.lo.u32 t6, %8, %14;\n\tmul.lo.u32 t7, %8, %15;\n\tmad.hi.cc.u32 t2, %8, %9, t2;\n\tmadc.hi.cc.u32 t3, %8, %10, t3;\n\tmadc.hi.cc.u32 t4, %8, %11, t4;\n\tmadc.hi.cc.u32 t5, %8, %12, t5;\n\tmadc.hi.cc.u32 t6, %8, %13, t6;\n\tmadc.hi.cc.u32 t7, %8, %14, t7;\n\tmadc.hi.u32 t8, %8, %15, 0;\n\tmad.lo.cc.u32 t3, %9, %10, t3;\n\tmadc.lo.cc.u32 t4, %9, %11, t4;\n\tmadc.lo.cc.u32 t5, %9, %12, t5;\n\tmadc.lo.cc.u32 t6, %9, %13, t6;\n\tmadc.lo.cc.u32 t7, %9, %14, t7;\n\tmadc.lo.cc.u32 t8, %9, %15, t8;\n\taddc.u32 t9, 0, 0;\n\tmad.hi.cc.u32 t4, %9, %10, t4;\n\tmadc.hi.cc.u32 t5, %9, %11, t5;\n\tmadc.hi.cc.u32 t6, %9, %12, t6;\n\tmadc.hi.cc.u32 t7, %9, %13, t7;\n\tmadc.hi.cc.u32 t8, %9, %14, t8;\n\tmadc.hi.u32 t9, %9, %15, t9;\n\tmad.lo.cc.u32 t5, %10, %11, t5;\n\tmadc.lo.cc.u32 t6, %10, %12, t6;\n\tmadc.lo.cc.u32 t7, %10, %13, t7;\n\tmadc.lo.cc.u32 t8, %10, %14, t8;\n\tmadc.lo.cc.u32 t9, %10, %15, t9;\n\taddc.u32 t10, 0, 0;\n\tmad.hi.cc.u32 t6, %10, %11, t6;\n\tmadc.hi.cc.u32 t7, %10, %12, t7;\n\tmadc.hi.cc.u32 t8, %10, %13, t8;\n\tmadc.hi.cc.u32 t9, %10, %14, t9;\n\tmadc.hi.u32 t10, %10, %15, t10;\n\tmad.lo.cc.u32 t7, %11, %12, t7;\n\tmadc.lo.cc.u32 t8, %11, %13, t8;\n\tmadc.lo.cc.u32 t9, %11, %14, t9;\n\tmadc.lo.cc.u32 t10, %11, %15, t10;\n\taddc.u32 t11, 0, 0;\n\tmad.hi.cc.u32 t8, %11, %12, t8;\n\tmadc.hi.cc.u32 t9, %11, %13, t9;\n\tmadc.hi.cc.u32 t10, %11, %14, t10;\n\tmadc.hi.u32 t11, %11, %15, t11;\n\tmad.lo.cc.u32 t9, %12, %13, t9;\n\tmadc.lo.cc.u32 t10, %12, %14, t10;\n\tmadc.lo.cc.u32 t11, %12, %15, t11;\n\taddc.u32 t12, 0, 0;\n\tmad.hi.cc.u32 t10, %12, %13, t10;\n\tmadc.hi.cc.u32 t11, %12, %14, t11;\n\tmadc.hi.u32 t12, %12, %15, t12;\n\tmad.lo.cc.u32 t11, %13, %14, t11;\n\tmadc.lo.cc.u32 t12, %13, %15, t12;\n\taddc.u32 t13, 0, 0;\n\tmad.hi.cc.u32 t12, %13, %14, t12;\n\tmadc.hi.u32 t13, %13, %15, t13;\n\tmad.lo.cc.u32 t13, %14, %15, t13;\n\taddc.u32 t14, 0, 0;\n\tmad.hi.u32 t14, %14, %15, t14;\n\tadd.cc.u32 t1, t1, t1;\n\taddc.cc.u32 t2, t2, t2;\n\taddc.cc.u32 t3, t3, t3;\n\taddc.cc.u32 t4, t4, t4;\n\taddc.cc.u32 t5, t5, t5;\n\taddc.cc.u32 t6, t6, t6;\n\taddc.cc.u32 t7, t7, t7;\n\taddc.cc.u32 t8, t8, t8;\n\taddc.cc.u32 t9, t9, t9;\n\taddc.cc.u32 t10, t10, t10;\n\taddc.cc.u32 t11, t11, t11;\n\taddc.cc.u32 t12, t12, t12;\n\taddc.cc.u32 t13, t13, t13;\n\taddc.cc.u32 t14, t14, t14;\n\taddc.u32 t15, 0, 0;\n\tmul.lo.u32 t0, %8, %8;\n\tmad.hi.cc.u32 t1, %8, %8, t1;\n\tmadc.lo.cc.u32 t2, %9, %9, t2;\n\tmadc.hi.cc.u32 t3, %9, %9, t3;\n\tmadc.lo.cc.u32 t4, %10, %10, t4;\n\tmadc.hi.cc.u32 t5, %10, %10, t5;\n\tmadc.lo.cc.u32 t6, %11, %11, t6;\n\tmadc.hi.cc.u32 t7, %11, %11, t7;\n\tmadc.lo.cc.u32 t8, %12, %12, t8;\n\tmadc.hi.cc.u32 t9, %12, %12, t9;\n\tmadc.lo.cc.u32 t10, %13, %13, t10;\n\tmadc.hi.cc.u32 t11, %13, %13, t11;\n\tmadc.lo.cc.u32 t12, %14, %14, t12;\n\tmadc.hi.cc.u32 t13, %14, %14, t13;\n\tmadc.lo.cc.u32 t14, %15, %15, t14;\n\tmadc.hi.u32 t15, %15, %15, t15;\n\tmad.lo.cc.u32 %0, t8, 38, t0;\n\tmadc.lo.cc.u32 %1, t9, 38, t1;\n\tmadc.lo.cc.u32 %2, t10, 38, t2;\n\tmadc.lo.cc.u32 %3, t11, 38, t3;\n\tmadc.lo.cc.u32 %4, t12, 38, t4;\n\tmadc.lo.cc.u32 %5, t13, 38, t5;\n\tmadc.lo.cc.u32 %6, t14, 38, t6;\n\tmadc.lo.cc.u32 %7, t15, 38, t7;\n\taddc.u32 c, 0, 0;\n\tmad.hi.cc.u32 %1, t8, 38, %1;\n\tmadc.hi.cc.u32 %2, t9, 38, %2;\n\tmadc.hi.cc.u32 %3, t10, 38, %3;\n\tmadc.hi.cc.u32 %4, t11, 38, %4;\n\tmadc.hi.cc.u32 %5, t12, 38, %5;\n\tmadc.hi.cc.u32 %6, t13, 38, %6;\n\tmadc.hi.cc.u32 %7, t14, 38, %7;\n\tmadc.hi.u32 c, t15, 38, c;\n\tmad.lo.cc.u32 %0, c, 38, %0;\n\taddc.cc.u32 %1, %1, 0;\n\taddc.cc.u32 %2, %2, 0;\n\taddc.cc.u32 %3, %3, 0;\n\taddc.cc.u32 %4, %4, 0;\n\taddc.cc.u32 %5, %5, 0;\n\taddc.cc.u32 %6, %6, 0;\n\taddc.cc.u32 %7, %7, 0;\n\taddc.u32 c, 0, 0;\n\tmad.lo.u32 %0, c, 38, %0;\n\t}"
        : "=r"(r.v[0]), "=r"(r.v[1]), "=r"(r.v[2]), "=r"(r.v[3]), "=r"(r.v[4]), "=r"(r.v[5]), "=r"(r.v[6]), "=r"(r.v[7])
        : "r"(a.v[0]), "r"(a.v[1]), "r"(a.v[2]), "r"(a.v[3]), "r"(a.v[4]), "r"(a.v[5]), "r"(a.v[6]), "r"(a.v[7]));
    return r;
}

// Conditional swap of two values: m is 0 (keep) or all ones (swap)
__device__ __forceinline__ void fe_cswap(fe &a, fe &b, u32 m) {
    #pragma unroll
    for (int i = 0; i < 8; i++) { u32 x = (a.v[i] ^ b.v[i]) & m; a.v[i] ^= x; b.v[i] ^= x; }
}

// The unique value in [0, p)
__device__ __forceinline__ fe fe_canon(fe a) {
    u32 top = a.v[7] >> 31;
    a.v[7] &= 0x7fffffffu;
    u64 c = (u64)a.v[0] + 19u * top;          // 2^255 = 19 (mod p); now a < 2^255 + 19
    a.v[0] = (u32)c;
    #pragma unroll
    for (int i = 1; i < 8; i++) { c = (c >> 32) + a.v[i]; a.v[i] = (u32)c; }
    fe t;                                      // a - p = a + 19 - 2^255, used if a >= p
    c = (u64)a.v[0] + 19u;
    t.v[0] = (u32)c;
    #pragma unroll
    for (int i = 1; i < 8; i++) { c = (c >> 32) + a.v[i]; t.v[i] = (u32)c; }
    u32 m = 0u - (t.v[7] >> 31);
    t.v[7] &= 0x7fffffffu;
    #pragma unroll
    for (int i = 0; i < 8; i++) a.v[i] = (t.v[i] & m) | (a.v[i] & ~m);
    return a;
}

__device__ fe fe_sqn(fe a, int n) {
    for (int i = 0; i < n; i++) a = fe_sq(a);
    return a;
}

// z^(p-2)
__device__ __noinline__ fe fe_invert(const fe &z) {
    fe z2 = fe_sqn(z, 1);
    fe t = fe_sqn(z2, 2);
    fe z9 = fe_mul(t, z);
    fe z11 = fe_mul(z9, z2);
    t = fe_sqn(z11, 1);
    fe z_5_0 = fe_mul(t, z9);
    t = fe_sqn(z_5_0, 5);   fe z_10_0 = fe_mul(t, z_5_0);
    t = fe_sqn(z_10_0, 10); fe z_20_0 = fe_mul(t, z_10_0);
    t = fe_sqn(z_20_0, 20); fe z_40_0 = fe_mul(t, z_20_0);
    t = fe_sqn(z_40_0, 10); fe z_50_0 = fe_mul(t, z_10_0);
    t = fe_sqn(z_50_0, 50); fe z_100_0 = fe_mul(t, z_50_0);
    t = fe_sqn(z_100_0, 100); fe z_200_0 = fe_mul(t, z_100_0);
    t = fe_sqn(z_200_0, 50); fe z_250_0 = fe_mul(t, z_50_0);
    t = fe_sqn(z_250_0, 5);
    return fe_mul(t, z11);
}

__device__ fe fe_frombytes(const u8* b) {
    fe r;
    for (int i = 0; i < 8; i++)
        r.v[i] = b[4 * i] | ((u32)b[4 * i + 1] << 8) | ((u32)b[4 * i + 2] << 16) | ((u32)b[4 * i + 3] << 24);
    return r;
}

// First 8 bytes of the canonical encoding, as a big-endian number
__device__ __forceinline__ u64 fe_prefix(fe a) {
    a = fe_canon(a);
    return bswap64((u64)a.v[0] | ((u64)a.v[1] << 32));
}

// ---------------- Addresses and patterns ----------------
// An address as bits: A[0..3] are the public key as big-endian words (also the message
// words of its checksum hash), the top half of A[4] is the 4-byte checksum, and the rest
// is zero. Character k of the address is bits 5k..5k+4, counted from the top of A[0].
#define AWORDS 6

// The 64 address bits starting at bit o (o <= 285)
__device__ __forceinline__ u64 addr_bits(const u64* A, int o) {
    int i = o >> 6, r = o & 63;
    return r ? (A[i] << r) | (A[i + 1] >> (64 - r)) : A[i];
}

// Patterns are compared 12 characters (60 bits) at a time, as 5-bit lanes at the top of a
// 64-bit word. LANE_TOP has the top bit of each lane, LANE_LOW its four lower bits.
#define LANE_TOP 0x8421084210842100ULL
#define LANE_LOW 0x7bdef7bdef7bdef0ULL
// Top bit of each lane that is not zero. No carries cross lanes: 15 + 15 < 32.
__device__ __forceinline__ u64 lanes_nonzero(u64 x) {
    return (((x & LANE_LOW) + LANE_LOW) | x) & LANE_TOP;
}

// Pattern table, TGT_WORDS words per pattern: its length, then for each 12-character chunk
// its characters, the characters with look-alikes swapped in, and the mask of its lanes
#define TGT_WORDS 16

// Do 12 characters at w match a chunk? With look-alikes each lane may hold either spelling.
__device__ __forceinline__ bool chunk_ok(u64 w, u64 val, u64 alt, u64 mask, bool look) {
    if (look) return (lanes_nonzero(w ^ val) & lanes_nonzero(w ^ alt) & mask & LANE_TOP) == 0;
    return ((w ^ val) & mask) == 0;
}

// The rest of pattern T, after its first chunk, at character s
__device__ bool rest_ok(const u64* A, const u64* __restrict__ T, int s, int L, bool look) {
    for (int c = 1; 12 * c < L; c++) {
        u64 w = addr_bits(A, 5 * (s + 12 * c));
        if (!chunk_ok(w, T[1 + 3 * c], T[2 + 3 * c], T[3 + 3 * c], look)) return false;
    }
    return true;
}

// flags: 1 = start, 2 = anywhere, 4 = end, 8 = look-alikes
__device__ bool matches(const u64* A, const u64* __restrict__ tgt, int nt, int flags) {
    bool look = (flags & 8) != 0;
    for (int t = 0; t < nt; t++) {
        const u64* T = tgt + t * TGT_WORDS;
        int L = (int)T[0];
        u64 val = T[1], alt = T[2], mask = T[3];
        #define TRY(s) if (chunk_ok(addr_bits(A, 5 * (s)), val, alt, mask, look) && rest_ok(A, T, (s), L, look)) return true;
        if (flags & 1) TRY(0)
        if (flags & 4) TRY(58 - L)
        if (flags & 2) {
            for (int s = 0; s + L <= 58; s++) TRY(s)
        }
        #undef TRY
    }
    return false;
}

// Is this number (below 2^63) in the hash table? Entries are (number | 1<<63), 0 = empty, linear
// probing, slot = (entry * 0x9E3779B97F4A7C15) >> (64 - ht_bits).
__device__ __forceinline__ bool in_table(const u64* __restrict__ ht, u32 ht_bits, u64 key) {
    u64 hmask = (1ULL << ht_bits) - 1ULL;
    key |= 1ULL << 63;
    u64 slot = (key * 0x9E3779B97F4A7C15ULL) >> (64 - ht_bits);
    while (true) {
        u64 e = ht[slot];
        if (e == key) return true;
        if (e == 0ULL) return false;
        slot = (slot + 1ULL) & hmask;
    }
}
