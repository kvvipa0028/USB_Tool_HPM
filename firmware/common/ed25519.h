#ifndef BRIDGE_COMMON_ED25519_H
#define BRIDGE_COMMON_ED25519_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

void bridge_ed25519_public_key(uint8_t pub[32], const uint8_t seed[32]);
void bridge_ed25519_sign(uint8_t sig[64], const uint8_t *msg, size_t msg_len,
                         const uint8_t seed[32]);
bool bridge_ed25519_verify(const uint8_t sig[64], const uint8_t *msg, size_t msg_len,
                           const uint8_t pub[32]);

#endif
