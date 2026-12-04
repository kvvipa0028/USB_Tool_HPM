#include "ed25519.h"

#include <string.h>

typedef int64_t gf[16];

static uint64_t rotr64(uint64_t x, uint32_t n) {
    return (x >> n) | (x << (64U - n));
}

static uint64_t load_be64(const uint8_t *p) {
    uint64_t v = 0;
    for (size_t i = 0; i < 8U; i++) {
        v = (v << 8U) | (uint64_t)p[i];
    }
    return v;
}

static void store_be64(uint8_t *p, uint64_t v) {
    for (size_t i = 0; i < 8U; i++) {
        p[7U - i] = (uint8_t)(v >> (i * 8U));
    }
}

static const uint64_t K512[80] = {
    0x428a2f98d728ae22ULL, 0x7137449123ef65cdULL, 0xb5c0fbcfec4d3b2fULL, 0xe9b5dba58189dbbcULL,
    0x3956c25bf348b538ULL, 0x59f111f1b605d019ULL, 0x923f82a4af194f9bULL, 0xab1c5ed5da6d8118ULL,
    0xd807aa98a3030242ULL, 0x12835b0145706fbeULL, 0x243185be4ee4b28cULL, 0x550c7dc3d5ffb4e2ULL,
    0x72be5d74f27b896fULL, 0x80deb1fe3b1696b1ULL, 0x9bdc06a725c71235ULL, 0xc19bf174cf692694ULL,
    0xe49b69c19ef14ad2ULL, 0xefbe4786384f25e3ULL, 0x0fc19dc68b8cd5b5ULL, 0x240ca1cc77ac9c65ULL,
    0x2de92c6f592b0275ULL, 0x4a7484aa6ea6e483ULL, 0x5cb0a9dcbd41fbd4ULL, 0x76f988da831153b5ULL,
    0x983e5152ee66dfabULL, 0xa831c66d2db43210ULL, 0xb00327c898fb213fULL, 0xbf597fc7beef0ee4ULL,
    0xc6e00bf33da88fc2ULL, 0xd5a79147930aa725ULL, 0x06ca6351e003826fULL, 0x142929670a0e6e70ULL,
    0x27b70a8546d22ffcULL, 0x2e1b21385c26c926ULL, 0x4d2c6dfc5ac42aedULL, 0x53380d139d95b3dfULL,
    0x650a73548baf63deULL, 0x766a0abb3c77b2a8ULL, 0x81c2c92e47edaee6ULL, 0x92722c851482353bULL,
    0xa2bfe8a14cf10364ULL, 0xa81a664bbc423001ULL, 0xc24b8b70d0f89791ULL, 0xc76c51a30654be30ULL,
    0xd192e819d6ef5218ULL, 0xd69906245565a910ULL, 0xf40e35855771202aULL, 0x106aa07032bbd1b8ULL,
    0x19a4c116b8d2d0c8ULL, 0x1e376c085141ab53ULL, 0x2748774cdf8eeb99ULL, 0x34b0bcb5e19b48a8ULL,
    0x391c0cb3c5c95a63ULL, 0x4ed8aa4ae3418acbULL, 0x5b9cca4f7763e373ULL, 0x682e6ff3d6b2b8a3ULL,
    0x748f82ee5defb2fcULL, 0x78a5636f43172f60ULL, 0x84c87814a1f0ab72ULL, 0x8cc702081a6439ecULL,
    0x90befffa23631e28ULL, 0xa4506cebde82bde9ULL, 0xbef9a3f7b2c67915ULL, 0xc67178f2e372532bULL,
    0xca273eceea26619cULL, 0xd186b8c721c0c207ULL, 0xeada7dd6cde0eb1eULL, 0xf57d4f7fee6ed178ULL,
    0x06f067aa72176fbaULL, 0x0a637dc5a2c898a6ULL, 0x113f9804bef90daeULL, 0x1b710b35131c471bULL,
    0x28db77f523047d84ULL, 0x32caab7b40c72493ULL, 0x3c9ebe0a15c9bebcULL, 0x431d67c49c100d4cULL,
    0x4cc5d4becb3e42b6ULL, 0x597f299cfc657e2aULL, 0x5fcb6fab3ad6faecULL, 0x6c44198c4a475817ULL
};

typedef struct {
    uint64_t state[8];
    uint8_t buf[128];
    size_t buflen;
    uint64_t len_lo;
    uint64_t len_hi;
} sha512_ctx_t;

static void sha512_transform(sha512_ctx_t *ctx, const uint8_t block[128]) {
    uint64_t w[80];
    for (size_t i = 0; i < 16U; i++) {
        w[i] = load_be64(&block[i * 8U]);
    }
    for (size_t i = 16U; i < 80U; i++) {
        uint64_t s0 = rotr64(w[i - 15U], 1U) ^ rotr64(w[i - 15U], 8U) ^ (w[i - 15U] >> 7U);
        uint64_t s1 = rotr64(w[i - 2U], 19U) ^ rotr64(w[i - 2U], 61U) ^ (w[i - 2U] >> 6U);
        w[i] = w[i - 16U] + s0 + w[i - 7U] + s1;
    }

    uint64_t a = ctx->state[0], b = ctx->state[1], c = ctx->state[2], d = ctx->state[3];
    uint64_t e = ctx->state[4], f = ctx->state[5], g = ctx->state[6], h = ctx->state[7];
    for (size_t i = 0; i < 80U; i++) {
        uint64_t S1 = rotr64(e, 14U) ^ rotr64(e, 18U) ^ rotr64(e, 41U);
        uint64_t ch = (e & f) ^ ((~e) & g);
        uint64_t temp1 = h + S1 + ch + K512[i] + w[i];
        uint64_t S0 = rotr64(a, 28U) ^ rotr64(a, 34U) ^ rotr64(a, 39U);
        uint64_t maj = (a & b) ^ (a & c) ^ (b & c);
        uint64_t temp2 = S0 + maj;
        h = g; g = f; f = e; e = d + temp1;
        d = c; c = b; b = a; a = temp1 + temp2;
    }
    ctx->state[0] += a; ctx->state[1] += b; ctx->state[2] += c; ctx->state[3] += d;
    ctx->state[4] += e; ctx->state[5] += f; ctx->state[6] += g; ctx->state[7] += h;
}

static void sha512_init(sha512_ctx_t *ctx) {
    ctx->buflen = 0U;
    ctx->len_lo = 0U;
    ctx->len_hi = 0U;
    ctx->state[0] = 0x6a09e667f3bcc908ULL;
    ctx->state[1] = 0xbb67ae8584caa73bULL;
    ctx->state[2] = 0x3c6ef372fe94f82bULL;
    ctx->state[3] = 0xa54ff53a5f1d36f1ULL;
    ctx->state[4] = 0x510e527fade682d1ULL;
    ctx->state[5] = 0x9b05688c2b3e6c1fULL;
    ctx->state[6] = 0x1f83d9abfb41bd6bULL;
    ctx->state[7] = 0x5be0cd19137e2179ULL;
}

static void sha512_update(sha512_ctx_t *ctx, const uint8_t *data, size_t len) {
    for (size_t i = 0; i < len; i++) {
        ctx->buf[ctx->buflen++] = data[i];
        if (ctx->buflen == 128U) {
            sha512_transform(ctx, ctx->buf);
            uint64_t prev = ctx->len_lo;
            ctx->len_lo += 1024U;
            if (ctx->len_lo < prev) ctx->len_hi++;
            ctx->buflen = 0U;
        }
    }
}

static void sha512_final(sha512_ctx_t *ctx, uint8_t out[64]) {
    uint64_t add_bits = (uint64_t)ctx->buflen * 8U;
    uint64_t prev = ctx->len_lo;
    ctx->len_lo += add_bits;
    if (ctx->len_lo < prev) ctx->len_hi++;

    size_t i = ctx->buflen;
    ctx->buf[i++] = 0x80U;
    if (i > 112U) {
        while (i < 128U) ctx->buf[i++] = 0x00U;
        sha512_transform(ctx, ctx->buf);
        i = 0U;
    }
    while (i < 112U) ctx->buf[i++] = 0x00U;
    store_be64(&ctx->buf[112], ctx->len_hi);
    store_be64(&ctx->buf[120], ctx->len_lo);
    sha512_transform(ctx, ctx->buf);

    for (size_t j = 0; j < 8U; j++) {
        store_be64(&out[j * 8U], ctx->state[j]);
    }
}

/* Field arithmetic over GF(2^255 - 19), 16 limbs base 2^16 */
static void set25519(gf r, const gf a) {
    for (size_t i = 0; i < 16U; i++) r[i] = a[i];
}

/* Arithmetic right-shift helper keeps UBSan clean on negative inputs. */
static int64_t asr16(int64_t x) {
    if (x >= 0) return x >> 16;
    uint64_t ux = (uint64_t)x;
    return (int64_t)((ux >> 16) | 0xFFFF000000000000ULL);
}

static int64_t asr8(int64_t x) {
    if (x >= 0) return x >> 8;
    uint64_t ux = (uint64_t)x;
    return (int64_t)((ux >> 8) | 0xFF00000000000000ULL);
}

static int64_t asr4(int64_t x) {
    if (x >= 0) return x >> 4;
    uint64_t ux = (uint64_t)x;
    return (int64_t)((ux >> 4) | 0xF000000000000000ULL);
}

static void carry25519(gf o) {
    for (size_t i = 0; i < 16U; i++) {
        o[i] += 65536LL;
        int64_t c = asr16(o[i]);
        if (i < 15U) {
            o[i + 1U] += c - 1LL;
        } else {
            o[0] += 38LL * (c - 1LL);
        }
        o[i] -= c * 65536LL;
    }
}

static void sel25519(gf p, gf q, int b) {
    int64_t c = ~(b - 1);
    for (size_t i = 0; i < 16U; i++) {
        int64_t t = c & (p[i] ^ q[i]);
        p[i] ^= t;
        q[i] ^= t;
    }
}

static void gf_add(gf o, const gf a, const gf b) {
    for (size_t i = 0; i < 16U; i++) o[i] = a[i] + b[i];
}

static void gf_sub(gf o, const gf a, const gf b) {
    for (size_t i = 0; i < 16U; i++) o[i] = a[i] - b[i];
}

static void gf_mul(gf o, const gf a, const gf b) {
    int64_t t[31];
    for (size_t i = 0; i < 31U; i++) t[i] = 0;
    for (size_t i = 0; i < 16U; i++) {
        for (size_t j = 0; j < 16U; j++) {
            t[i + j] += a[i] * b[j];
        }
    }
    for (size_t i = 0; i < 15U; i++) {
        t[i] += 38LL * t[i + 16U];
    }
    for (size_t i = 0; i < 16U; i++) o[i] = t[i];
    carry25519(o);
    carry25519(o);
}

static void gf_sq(gf o, const gf a) {
    gf_mul(o, a, a);
}

static void inv25519(gf o, const gf i) {
    gf c;
    set25519(c, i);
    for (int a = 253; a >= 0; a--) {
        gf_sq(c, c);
        if (a != 2 && a != 4) gf_mul(c, c, i);
    }
    set25519(o, c);
}

static void pow2523(gf o, const gf i) {
    gf c;
    set25519(c, i);
    for (int a = 250; a >= 0; a--) {
        gf_sq(c, c);
        if (a != 1) gf_mul(c, c, i);
    }
    set25519(o, c);
}

static void pack25519(uint8_t o[32], const gf n) {
    gf m, t;
    set25519(t, n);
    carry25519(t);
    carry25519(t);
    carry25519(t);
    for (int j = 0; j < 2; j++) {
        m[0] = t[0] - 0xffedLL;
        for (size_t i = 1U; i < 15U; i++) {
            m[i] = t[i] - 0xffffLL - ((m[i - 1U] >> 16) & 1LL);
            m[i - 1U] &= 0xffffLL;
        }
        m[15] = t[15] - 0x7fffLL - ((m[14] >> 16) & 1LL);
        int b = (int)((m[15] >> 16) & 1LL);
        m[14] &= 0xffffLL;
        sel25519(t, m, 1 - b);
    }
    for (size_t i = 0; i < 16U; i++) {
        o[2U * i] = (uint8_t)((uint64_t)t[i] & 0xffU);
        o[2U * i + 1U] = (uint8_t)(((uint64_t)t[i] >> 8U) & 0xffU);
    }
}

static void unpack25519(gf o, const uint8_t n[32]) {
    for (size_t i = 0; i < 16U; i++) {
        o[i] = (int64_t)((uint64_t)n[2U * i] + ((uint64_t)n[2U * i + 1U] << 8U));
    }
    o[15] &= 0x7fffLL;
}

static int neq25519(const gf a, const gf b) {
    uint8_t c[32], d[32];
    pack25519(c, a);
    pack25519(d, b);
    uint8_t diff = 0U;
    for (size_t i = 0; i < 32U; i++) diff |= (uint8_t)(c[i] ^ d[i]);
    return diff != 0U;
}

static uint8_t par25519(const gf a) {
    uint8_t d[32];
    pack25519(d, a);
    return (uint8_t)(d[0] & 1U);
}

static const gf GF_D = {
    0x78a3, 0x1359, 0x4dca, 0x75eb, 0xd8ab, 0x4141, 0x0a4d, 0x0070,
    0xe898, 0x7779, 0x4079, 0x8cc7, 0xfe73, 0x2b6f, 0x6cee, 0x5203
};
static const gf GF_D2 = {
    0xf159, 0x26b2, 0x9b94, 0xebd6, 0xb156, 0x8283, 0x149a, 0x00e0,
    0xd130, 0xeef3, 0x80f2, 0x198e, 0xfce7, 0x56df, 0xd9dc, 0x2406
};
static const gf GF_X = {
    0xd51a, 0x8f25, 0x2d60, 0xc956, 0xa7b2, 0x9525, 0xc760, 0x692c,
    0xdc5c, 0xfdd6, 0xe231, 0xc0a4, 0x53fe, 0xcd6e, 0x36d3, 0x2169
};
static const gf GF_Y = {
    0x6658, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666,
    0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666
};
static const gf GF_I = {
    0xa0b0, 0x4a0e, 0x1b27, 0xc4ee, 0xe478, 0xad2f, 0x1806, 0x2f43,
    0xd7a7, 0x3dfb, 0x0099, 0x2b4d, 0xdf0b, 0x4fc1, 0x2480, 0x2b83
};
static const gf GF_0 = {0};
static const gf GF_1 = {1};

static void pt_add(gf p[4], const gf q[4]) {
    gf a, b, c, d, t, e, f, g, h;
    gf_sub(a, p[1], p[0]);
    gf_sub(t, q[1], q[0]);
    gf_mul(a, a, t);
    gf_add(b, p[0], p[1]);
    gf_add(t, q[0], q[1]);
    gf_mul(b, b, t);
    gf_mul(c, p[3], q[3]);
    gf_mul(c, c, GF_D2);
    gf_mul(d, p[2], q[2]);
    gf_add(d, d, d);
    gf_sub(e, b, a);
    gf_sub(f, d, c);
    gf_add(g, d, c);
    gf_add(h, b, a);

    gf_mul(p[0], e, f);
    gf_mul(p[1], h, g);
    gf_mul(p[2], g, f);
    gf_mul(p[3], e, h);
}

static void pt_cswap(gf p[4], gf q[4], uint8_t b) {
    for (size_t i = 0; i < 4U; i++) {
        sel25519(p[i], q[i], (int)b);
    }
}

static void scalarmult(gf p[4], const gf q_in[4], const uint8_t s[32]) {
    gf q[4];
    for (size_t j = 0; j < 4U; j++) set25519(q[j], q_in[j]);
    set25519(p[0], GF_0);
    set25519(p[1], GF_1);
    set25519(p[2], GF_1);
    set25519(p[3], GF_0);
    for (int i = 255; i >= 0; i--) {
        uint8_t b = (uint8_t)((s[(size_t)i / 8U] >> ((unsigned)i & 7U)) & 1U);
        pt_cswap(p, q, b);
        pt_add(q, p);
        pt_add(p, p);
        pt_cswap(p, q, b);
    }
}

static void scalarbase(gf p[4], const uint8_t s[32]) {
    gf q[4];
    set25519(q[0], GF_X);
    set25519(q[1], GF_Y);
    set25519(q[2], GF_1);
    gf_mul(q[3], GF_X, GF_Y);
    scalarmult(p, q, s);
}

static void pack_pt(uint8_t r[32], gf p[4]) {
    gf tx, ty, zi;
    inv25519(zi, p[2]);
    gf_mul(tx, p[0], zi);
    gf_mul(ty, p[1], zi);
    pack25519(r, ty);
    r[31] ^= (uint8_t)(par25519(tx) << 7U);
}

static int unpackneg(gf r[4], const uint8_t p[32]) {
    gf t, chk, num, den, den2, den4, den6;
    set25519(r[2], GF_1);
    unpack25519(r[1], p);
    gf_sq(num, r[1]);
    gf_mul(den, num, GF_D);
    gf_sub(num, num, r[2]);
    gf_add(den, r[2], den);

    gf_sq(den2, den);
    gf_sq(den4, den2);
    gf_mul(den6, den4, den2);
    gf_mul(t, den6, den);
    gf_mul(t, t, num);

    pow2523(t, t);
    gf_mul(t, t, num);
    gf_mul(t, t, den);
    gf_mul(t, t, den);
    gf_mul(r[0], t, den);

    gf_sq(chk, r[0]);
    gf_mul(chk, chk, den);
    if (neq25519(chk, num)) gf_mul(r[0], r[0], GF_I);

    gf_sq(chk, r[0]);
    gf_mul(chk, chk, den);
    if (neq25519(chk, num)) return -1;

    if (par25519(r[0]) == ((p[31] >> 7U) & 1U)) {
        gf_sub(r[0], GF_0, r[0]);
    }
    gf_mul(r[3], r[0], r[1]);
    return 0;
}

/* Group order L in little-endian bytes */
static const uint8_t L_ORDER[32] = {
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58,
    0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10
};

static bool scalar_lt_l(const uint8_t s[32]) {
    for (int i = 31; i >= 0; i--) {
        if (s[i] < L_ORDER[i]) return true;
        if (s[i] > L_ORDER[i]) return false;
    }
    return false;
}

static void mod_l(uint8_t r[32], int64_t x[64]) {
    for (size_t i = 63U; i >= 32U; i--) {
        int64_t carry = 0;
        for (size_t j = i - 32U, k = i - 12U; j < k; j++) {
            x[j] += carry - 16LL * x[i] * (int64_t)L_ORDER[j - (i - 32U)];
            carry = (x[j] + 128LL < 0)
                ? -((-x[j] - 128LL + 255LL) / 256LL)
                : ((x[j] + 128LL) / 256LL);
            x[j] -= carry * 256LL;
        }
        x[i - 12U] += carry;
        x[i] = 0;
    }
    int64_t carry = 0;
    int64_t q31 = asr4(x[31]);
    for (size_t j = 0; j < 32U; j++) {
        x[j] += carry - q31 * (int64_t)L_ORDER[j];
        carry = asr8(x[j]);
        x[j] -= carry * 256LL;
    }
    for (size_t j = 0; j < 32U; j++) {
        x[j] -= carry * (int64_t)L_ORDER[j];
    }
    for (size_t i = 0; i < 32U; i++) {
        int64_t c = asr8(x[i]);
        x[i + 1U] += c;
        r[i] = (uint8_t)((uint64_t)x[i] & 0xffU);
    }
}

static void reduce_l(uint8_t r[64]) {
    int64_t x[64];
    for (size_t i = 0; i < 64U; i++) x[i] = (int64_t)r[i];
    memset(r, 0, 64U);
    mod_l(r, x);
}

static void clamp_scalar(uint8_t s[32]) {
    s[0] &= 248U;
    s[31] &= 127U;
    s[31] |= 64U;
}

void bridge_ed25519_public_key(uint8_t pub[32], const uint8_t seed[32]) {
    sha512_ctx_t ctx;
    uint8_t d[64];
    gf p[4];

    sha512_init(&ctx);
    sha512_update(&ctx, seed, 32U);
    sha512_final(&ctx, d);
    clamp_scalar(d);

    scalarbase(p, d);
    pack_pt(pub, p);
}

void bridge_ed25519_sign(uint8_t sig[64], const uint8_t *msg, size_t msg_len,
                         const uint8_t seed[32]) {
    sha512_ctx_t ctx;
    uint8_t d[64], pub[32], r[64], hram[64];
    int64_t x[64];
    gf p[4];

    sha512_init(&ctx);
    sha512_update(&ctx, seed, 32U);
    sha512_final(&ctx, d);
    clamp_scalar(d);

    scalarbase(p, d);
    pack_pt(pub, p);

    sha512_init(&ctx);
    sha512_update(&ctx, &d[32], 32U);
    if (msg_len > 0U) sha512_update(&ctx, msg, msg_len);
    sha512_final(&ctx, r);
    reduce_l(r);

    scalarbase(p, r);
    pack_pt(&sig[0], p);

    sha512_init(&ctx);
    sha512_update(&ctx, &sig[0], 32U);
    sha512_update(&ctx, pub, 32U);
    if (msg_len > 0U) sha512_update(&ctx, msg, msg_len);
    sha512_final(&ctx, hram);
    reduce_l(hram);

    for (size_t i = 0; i < 64U; i++) x[i] = 0;
    for (size_t i = 0; i < 32U; i++) x[i] = (int64_t)r[i];
    for (size_t i = 0; i < 32U; i++) {
        for (size_t j = 0; j < 32U; j++) {
            x[i + j] += (int64_t)hram[i] * (int64_t)d[j];
        }
    }
    mod_l(&sig[32], x);
}

bool bridge_ed25519_verify(const uint8_t sig[64], const uint8_t *msg, size_t msg_len,
                           const uint8_t pub[32]) {
    gf p[4], q[4];
    uint8_t h[64], r_check[32];
    sha512_ctx_t ctx;

    if (!scalar_lt_l(&sig[32])) return false;
    if (unpackneg(q, pub) != 0) return false;

    sha512_init(&ctx);
    sha512_update(&ctx, &sig[0], 32U);
    sha512_update(&ctx, pub, 32U);
    if (msg_len > 0U) sha512_update(&ctx, msg, msg_len);
    sha512_final(&ctx, h);
    reduce_l(h);

    scalarmult(p, q, h);
    scalarbase(q, &sig[32]);
    pt_add(p, q);
    pack_pt(r_check, p);

    uint8_t diff = 0U;
    for (size_t i = 0; i < 32U; i++) diff |= (uint8_t)(r_check[i] ^ sig[i]);
    return diff == 0U;
}
