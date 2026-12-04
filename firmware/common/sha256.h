#ifndef BRIDGE_COMMON_SHA256_H
#define BRIDGE_COMMON_SHA256_H

#include <stddef.h>
#include <stdint.h>

typedef struct {
    uint32_t state[8];
    uint64_t bitlen;
    uint8_t data[64];
    size_t datalen;
} bridge_sha256_t;

void bridge_sha256_init(bridge_sha256_t *ctx);
void bridge_sha256_update(bridge_sha256_t *ctx, const uint8_t *data, size_t len);
void bridge_sha256_final(bridge_sha256_t *ctx, uint8_t hash[32]);
void bridge_sha256(const uint8_t *data, size_t len, uint8_t hash[32]);

#endif
