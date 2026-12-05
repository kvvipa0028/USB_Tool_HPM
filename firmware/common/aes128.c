#include "aes128.h"

#include <string.h>

static const uint8_t AES_SBOX[256] = {
    0x63U, 0x7CU, 0x77U, 0x7BU, 0xF2U, 0x6BU, 0x6FU, 0xC5U, 0x30U, 0x01U, 0x67U, 0x2BU, 0xFEU, 0xD7U, 0xABU, 0x76U,
    0xCAU, 0x82U, 0xC9U, 0x7DU, 0xFAU, 0x59U, 0x47U, 0xF0U, 0xADU, 0xD4U, 0xA2U, 0xAFU, 0x9CU, 0xA4U, 0x72U, 0xC0U,
    0xB7U, 0xFDU, 0x93U, 0x26U, 0x36U, 0x3FU, 0xF7U, 0xCCU, 0x34U, 0xA5U, 0xE5U, 0xF1U, 0x71U, 0xD8U, 0x31U, 0x15U,
    0x04U, 0xC7U, 0x23U, 0xC3U, 0x18U, 0x96U, 0x05U, 0x9AU, 0x07U, 0x12U, 0x80U, 0xE2U, 0xEBU, 0x27U, 0xB2U, 0x75U,
    0x09U, 0x83U, 0x2CU, 0x1AU, 0x1BU, 0x6EU, 0x5AU, 0xA0U, 0x52U, 0x3BU, 0xD6U, 0xB3U, 0x29U, 0xE3U, 0x2FU, 0x84U,
    0x53U, 0xD1U, 0x00U, 0xEDU, 0x20U, 0xFCU, 0xB1U, 0x5BU, 0x6AU, 0xCBU, 0xBEU, 0x39U, 0x4AU, 0x4CU, 0x58U, 0xCFU,
    0xD0U, 0xEFU, 0xAAU, 0xFBU, 0x43U, 0x4DU, 0x33U, 0x85U, 0x45U, 0xF9U, 0x02U, 0x7FU, 0x50U, 0x3CU, 0x9FU, 0xA8U,
    0x51U, 0xA3U, 0x40U, 0x8FU, 0x92U, 0x9DU, 0x38U, 0xF5U, 0xBCU, 0xB6U, 0xDAU, 0x21U, 0x10U, 0xFFU, 0xF3U, 0xD2U,
    0xCDU, 0x0CU, 0x13U, 0xECU, 0x5FU, 0x97U, 0x44U, 0x17U, 0xC4U, 0xA7U, 0x7EU, 0x3DU, 0x64U, 0x5DU, 0x19U, 0x73U,
    0x60U, 0x81U, 0x4FU, 0xDCU, 0x22U, 0x2AU, 0x90U, 0x88U, 0x46U, 0xEEU, 0xB8U, 0x14U, 0xDEU, 0x5EU, 0x0BU, 0xDBU,
    0xE0U, 0x32U, 0x3AU, 0x0AU, 0x49U, 0x06U, 0x24U, 0x5CU, 0xC2U, 0xD3U, 0xACU, 0x62U, 0x91U, 0x95U, 0xE4U, 0x79U,
    0xE7U, 0xC8U, 0x37U, 0x6DU, 0x8DU, 0xD5U, 0x4EU, 0xA9U, 0x6CU, 0x56U, 0xF4U, 0xEAU, 0x65U, 0x7AU, 0xAEU, 0x08U,
    0xBAU, 0x78U, 0x25U, 0x2EU, 0x1CU, 0xA6U, 0xB4U, 0xC6U, 0xE8U, 0xDDU, 0x74U, 0x1FU, 0x4BU, 0xBDU, 0x8BU, 0x8AU,
    0x70U, 0x3EU, 0xB5U, 0x66U, 0x48U, 0x03U, 0xF6U, 0x0EU, 0x61U, 0x35U, 0x57U, 0xB9U, 0x86U, 0xC1U, 0x1DU, 0x9EU,
    0xE1U, 0xF8U, 0x98U, 0x11U, 0x69U, 0xD9U, 0x8EU, 0x94U, 0x9BU, 0x1EU, 0x87U, 0xE9U, 0xCEU, 0x55U, 0x28U, 0xDFU,
    0x8CU, 0xA1U, 0x89U, 0x0DU, 0xBFU, 0xE6U, 0x42U, 0x68U, 0x41U, 0x99U, 0x2DU, 0x0FU, 0xB0U, 0x54U, 0xBBU, 0x16U
};

static const uint8_t AES_RCON[11] = {
    0x00U, 0x01U, 0x02U, 0x04U, 0x08U, 0x10U, 0x20U, 0x40U, 0x80U, 0x1BU, 0x36U
};

static uint8_t xtime(uint8_t x) {
    return (uint8_t)((uint8_t)(x << 1U) ^ (((x >> 7U) & 1U) ? 0x1BU : 0x00U));
}

static void aes128_key_expand(const uint8_t key[16], uint8_t rk[176]) {
    memcpy(rk, key, 16U);
    uint32_t bytes = 16U;
    uint32_t rcon_i = 1U;
    while (bytes < 176U) {
        uint8_t t[4];
        t[0] = rk[bytes - 4U];
        t[1] = rk[bytes - 3U];
        t[2] = rk[bytes - 2U];
        t[3] = rk[bytes - 1U];
        if ((bytes & 0x0FU) == 0U) {
            uint8_t tmp = t[0];
            t[0] = (uint8_t)(AES_SBOX[t[1]] ^ AES_RCON[rcon_i++]);
            t[1] = AES_SBOX[t[2]];
            t[2] = AES_SBOX[t[3]];
            t[3] = AES_SBOX[tmp];
        }
        rk[bytes + 0U] = (uint8_t)(rk[bytes - 16U] ^ t[0]);
        rk[bytes + 1U] = (uint8_t)(rk[bytes - 15U] ^ t[1]);
        rk[bytes + 2U] = (uint8_t)(rk[bytes - 14U] ^ t[2]);
        rk[bytes + 3U] = (uint8_t)(rk[bytes - 13U] ^ t[3]);
        bytes += 4U;
    }
}

static void add_round_key(uint8_t state[16], const uint8_t *rk) {
    for (uint32_t i = 0U; i < 16U; i++) {
        state[i] ^= rk[i];
    }
}

static void sub_bytes(uint8_t state[16]) {
    for (uint32_t i = 0U; i < 16U; i++) {
        state[i] = AES_SBOX[state[i]];
    }
}

static void shift_rows(uint8_t s[16]) {
    /* Column-major state: index = col * 4 + row */
    uint8_t t = s[1];
    s[1] = s[5];
    s[5] = s[9];
    s[9] = s[13];
    s[13] = t;

    t = s[2];
    s[2] = s[10];
    s[10] = t;
    t = s[6];
    s[6] = s[14];
    s[14] = t;

    t = s[15];
    s[15] = s[11];
    s[11] = s[7];
    s[7] = s[3];
    s[3] = t;
}

static void mix_columns(uint8_t s[16]) {
    for (uint32_t c = 0U; c < 4U; c++) {
        uint8_t *col = s + (c * 4U);
        uint8_t a0 = col[0];
        uint8_t a1 = col[1];
        uint8_t a2 = col[2];
        uint8_t a3 = col[3];
        uint8_t xor_all = (uint8_t)(a0 ^ a1 ^ a2 ^ a3);
        col[0] = (uint8_t)(a0 ^ xor_all ^ xtime((uint8_t)(a0 ^ a1)));
        col[1] = (uint8_t)(a1 ^ xor_all ^ xtime((uint8_t)(a1 ^ a2)));
        col[2] = (uint8_t)(a2 ^ xor_all ^ xtime((uint8_t)(a2 ^ a3)));
        col[3] = (uint8_t)(a3 ^ xor_all ^ xtime((uint8_t)(a3 ^ a0)));
    }
}

static void aes128_encrypt_with_rk(const uint8_t rk[176],
                                   const uint8_t in[16],
                                   uint8_t out[16]) {
    uint8_t state[16];
    memcpy(state, in, 16U);
    add_round_key(state, rk);

    for (uint32_t round = 1U; round <= 9U; round++) {
        sub_bytes(state);
        shift_rows(state);
        mix_columns(state);
        add_round_key(state, rk + (round * 16U));
    }

    sub_bytes(state);
    shift_rows(state);
    add_round_key(state, rk + 160U);
    memcpy(out, state, 16U);
    memset(state, 0, sizeof(state));
}

void bridge_aes128_encrypt_block(const uint8_t key[16],
                                 const uint8_t in[16],
                                 uint8_t out[16]) {
    uint8_t rk[176];
    aes128_key_expand(key, rk);
    aes128_encrypt_with_rk(rk, in, out);
    memset(rk, 0, sizeof(rk));
}

void bridge_aes128_ctr_xor(const uint8_t key[16],
                           const uint8_t nonce[8],
                           uint32_t byte_offset,
                           const uint8_t *in,
                           uint8_t *out,
                           uint32_t len) {
    if (len == 0U) return;

    uint8_t rk[176];
    aes128_key_expand(key, rk);

    uint8_t ctr_blk[16];
    uint8_t keystream[16];
    memcpy(ctr_blk, nonce, 8U);
    ctr_blk[8] = 0U;
    ctr_blk[9] = 0U;
    ctr_blk[10] = 0U;
    ctr_blk[11] = 0U;

    uint32_t pos = 0U;
    while (pos < len) {
        uint32_t cur_off = byte_offset + pos;
        uint32_t blk_idx = cur_off >> 4U;
        uint32_t in_blk = cur_off & 0x0FU;

        ctr_blk[12] = (uint8_t)(blk_idx >> 24U);
        ctr_blk[13] = (uint8_t)(blk_idx >> 16U);
        ctr_blk[14] = (uint8_t)(blk_idx >> 8U);
        ctr_blk[15] = (uint8_t)blk_idx;

        aes128_encrypt_with_rk(rk, ctr_blk, keystream);

        uint32_t take = 16U - in_blk;
        if (take > (len - pos)) take = len - pos;
        for (uint32_t i = 0U; i < take; i++) {
            out[pos + i] = (uint8_t)(in[pos + i] ^ keystream[in_blk + i]);
        }
        pos += take;
    }

    memset(keystream, 0, sizeof(keystream));
    memset(ctr_blk, 0, sizeof(ctr_blk));
    memset(rk, 0, sizeof(rk));
}
