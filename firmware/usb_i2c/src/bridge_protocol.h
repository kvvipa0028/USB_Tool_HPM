#ifndef BRIDGE_PROTOCOL_H
#define BRIDGE_PROTOCOL_H
#include "i2c_port.h"

#define BRIDGE_USB_PAYLOAD_MAX 4592U
#define BRIDGE_USB_BUFFER_SIZE 4608U

typedef struct {
    uint8_t *response;
    uint16_t response_len;
    uint8_t command, pending, count;
    bridge_transfer_t transfer[BRIDGE_PORT_COUNT];
    bridge_result_t result[BRIDGE_PORT_COUNT];
    uint8_t data[BRIDGE_PORT_COUNT][256];
} bridge_protocol_t;
/* Portable parser shared by firmware and native contract tests. Keep both
 * buffers valid until completion. A full-size response buffer has
 * BRIDGE_USB_BUFFER_SIZE bytes. */
void bridge_protocol_start(bridge_protocol_t *, const uint8_t *request, uint32_t len,
                           uint16_t endpoint_mps, uint8_t *response);
bool bridge_protocol_poll(bridge_protocol_t *);
#endif
