#ifndef BRIDGE_COMMON_AES128_H
#define BRIDGE_COMMON_AES128_H

#include <stdint.h>

/* Standard FIPS-197 AES-128 single-block encryption. */
void bridge_aes128_encrypt_block(const uint8_t key[16],
                                 const uint8_t in[16],
                                 uint8_t out[16]);

/*
 * AES-128-CTR stream XOR supporting arbitrary byte offsets and chunk lengths.
 * Counter block layout: [nonce[0..7] || 0,0,0,0 || big_endian_u32(block_index)]
 * where block_index = byte_offset >> 4.
 */
void bridge_aes128_ctr_xor(const uint8_t key[16],
                           const uint8_t nonce[8],
                           uint32_t byte_offset,
                           const uint8_t *in,
                           uint8_t *out,
                           uint32_t len);

#endif
