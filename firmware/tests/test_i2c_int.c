#include "bridge_protocol.h"
#include "i2c_int.h"
#include "i2c_int_fake.h"
#include "i2c_int_hw.h"
#include "multibus.h"
#include "multibus_fake.h"
#include "io_fake.h"
#include <assert.h>
#include <stdio.h>
#include <string.h>

/* Local I2C port fake tracking queued/completed autonomous transfers. */
typedef struct {
    bridge_transfer_t xfer;
    uint8_t write_copy[256];
} fake_xfer_log_t;

static bridge_port_state_t fake_port_state;
static bool fake_xfer_active;
static bool fake_xfer_done;
static bridge_result_t fake_next_result;
static uint8_t fake_read_pattern[256];
static fake_xfer_log_t fake_log[32];
static unsigned fake_log_count;
static unsigned fake_mutations;

static void fake_i2c_reset(void)
{
    memset(&fake_port_state, 0, sizeof(fake_port_state));
    fake_port_state.config = (bridge_port_config_t){ BRIDGE_MASTER, 0x50, 100000, 25000, 500000 };
    fake_xfer_active = false;
    fake_xfer_done = false;
    fake_next_result = (bridge_result_t){ BRIDGE_OK, 0U };
    fake_log_count = 0U;
    fake_mutations = 0U;
    for (unsigned i = 0; i < 256U; ++i) {
        fake_read_pattern[i] = (uint8_t)(0x80U + i);
    }
}

void bridge_port_state(uint8_t port, bridge_port_state_t *out)
{
    assert(port < BRIDGE_PORT_COUNT);
    *out = fake_port_state;
    out->activity = fake_xfer_active ? 1U : 0U;
}

uint8_t bridge_port_configure(uint8_t port, const bridge_port_config_t *c, bool cas, uint64_t expected)
{
    (void)cas;
    (void)expected;
    assert(port < BRIDGE_PORT_COUNT);
    fake_port_state.config = *c;
    ++fake_port_state.config_generation;
    ++fake_mutations;
    return BRIDGE_OK;
}

uint8_t bridge_port_table_read(uint8_t port, uint16_t off, uint16_t n, uint8_t *out, uint64_t *gen)
{
    (void)port; (void)off; (void)n; (void)out; (void)gen;
    return BRIDGE_WRONG_ROLE;
}

uint8_t bridge_port_table_write(uint8_t port, uint16_t off, uint16_t n, const uint8_t *in,
                                bool cas, uint64_t expected, uint64_t *gen)
{
    (void)port; (void)off; (void)n; (void)in; (void)cas; (void)expected; (void)gen;
    return BRIDGE_WRONG_ROLE;
}

uint8_t bridge_port_transfer_validate(const bridge_transfer_t *t)
{
    if (t->port >= BRIDGE_PORT_COUNT || t->address < 0x08U || t->address > 0x77U ||
        t->write_len > 256U || t->read_len > 256U ||
        (!t->probe && !t->write_len && !t->read_len) ||
        t->speed_hz < 10000U || t->speed_hz > 1000000U) {
        return BRIDGE_BAD_REQUEST;
    }
    if (fake_port_state.config.role != BRIDGE_MASTER) {
        return BRIDGE_WRONG_ROLE;
    }
    return BRIDGE_OK;
}

void bridge_port_transfer_start(const bridge_transfer_t *t)
{
    assert(!fake_xfer_active);
    fake_xfer_active = true;
    fake_xfer_done = false;
    if (fake_log_count < 32U) {
        fake_xfer_log_t *entry = &fake_log[fake_log_count++];
        entry->xfer = *t;
        if (t->write_len && t->write_data) {
            memcpy(entry->write_copy, t->write_data, t->write_len);
        }
    }
    if (t->read_len && t->read_data) {
        memcpy(t->read_data, fake_read_pattern, t->read_len);
    }
}

bool bridge_port_transfer_result(uint8_t port, bridge_result_t *r)
{
    assert(port < BRIDGE_PORT_COUNT);
    if (!fake_xfer_done) {
        return false;
    }
    *r = fake_next_result;
    fake_xfer_active = false;
    fake_xfer_done = false;
    return true;
}

uint8_t bridge_port_recover_start(uint8_t port) { (void)port; return BRIDGE_OK; }
bool bridge_port_recover_result(uint8_t port, bridge_recovery_result_t *out)
{ (void)port; memset(out, 0, sizeof(*out)); return true; }
void bridge_ports_init(void) {}
void bridge_ports_poll(void) {}
void bridge_ports_abort(void) { fake_xfer_active = false; fake_xfer_done = false; }

static uint16_t get16(const uint8_t *b) { return (uint16_t)(b[0] | ((uint16_t)b[1] << 8)); }
static uint32_t get32(const uint8_t *b) { return (uint32_t)get16(b) | ((uint32_t)get16(b + 2) << 16); }
static uint64_t get64(const uint8_t *b) { return (uint64_t)get32(b) | ((uint64_t)get32(b + 4) << 32); }
static void put16(uint8_t *b, uint16_t n) { b[0] = (uint8_t)n; b[1] = (uint8_t)(n >> 8); }
static void put32(uint8_t *b, uint32_t n) { put16(b, (uint16_t)n); put16(b + 2, (uint16_t)(n >> 16)); }

static bridge_protocol_t p;
static uint8_t req[4700], rsp[4700];

static uint32_t build_req(uint8_t cmd, uint8_t seq, uint16_t wlen, uint16_t rlen, uint16_t mps)
{
    memset(req, 0, sizeof(req));
    memset(rsp, 0xCC, sizeof(rsp));
    req[0] = cmd;
    req[1] = seq;
    put16(req + 4, wlen);
    put16(req + 6, rlen);
    uint32_t n = 8U + wlen;
    return n + ((n % mps == 0U) ? 1U : 0U);
}

static void dispatch(uint32_t n, uint16_t mps)
{
    bridge_protocol_start(&p, req, n, mps, rsp);
    assert(rsp[0] == req[0] && rsp[1] == req[1] && rsp[3] == 0);
}

static uint32_t build_arm_req(uint8_t seq, uint8_t edge, uint8_t pull, uint8_t addr,
                              uint32_t speed_hz, uint32_t min_interval_us, uint16_t flags,
                              const uint8_t *w, uint8_t wlen, uint16_t rlen,
                              const uint8_t *pw, uint8_t pwlen, uint16_t mps)
{
    uint16_t total_w = (uint16_t)(24U + wlen + pwlen);
    uint32_t n = build_req(CMD_I2C_INT_CONFIG, seq, total_w, 32, mps);
    uint8_t *b = req + 8;
    b[0] = 1;
    b[1] = 0;
    b[2] = 1;
    b[3] = edge;
    b[4] = pull;
    b[5] = addr;
    b[6] = wlen;
    b[7] = pwlen;
    put16(b + 8, rlen);
    put16(b + 10, flags);
    put32(b + 12, speed_hz);
    put32(b + 16, min_interval_us);
    if (wlen) memcpy(b + 24, w, wlen);
    if (pwlen) memcpy(b + 24 + wlen, pw, pwlen);
    /* Recompute pad byte if padding changed? total_w already determined n. */
    if ((8U + total_w) % mps == 0U) req[8U + total_w] = 0;
    return n;
}

static uint32_t build_disarm_req(uint8_t seq, uint16_t mps)
{
    uint32_t n = build_req(CMD_I2C_INT_CONFIG, seq, 24, 32, mps);
    req[8] = 1;
    req[9] = 0;
    req[10] = 0;
    return n;
}

static void test_caps_and_validation(void)
{
    fake_i2c_reset();
    i2c_int_init();

    uint32_t n = build_req(CMD_I2C_INT_CAPS, 1, 0, 24, 64);
    dispatch(n, 64);
    assert(bridge_protocol_poll(&p) && rsp[2] == BRIDGE_OK && p.response_len == 32);
    assert(rsp[8] == 1 && rsp[9] == 1 && rsp[10] == 7 && rsp[11] == 7 && rsp[12] == 3);
    assert(rsp[13] == 16 && rsp[14] == 16);
    assert(get16(rsp + 16) == 256 && get16(rsp + 18) == 8192);
    assert(get32(rsp + 20) == 10000U && get32(rsp + 24) == 1000000U);
    assert(memcmp(rsp + 28, "PZ06", 4) == 0);

    /* Slave role blocks arming with BRIDGE_WRONG_ROLE. */
    fake_port_state.config.role = BRIDGE_SLAVE;
    const uint8_t wreg[2] = { 0x81, 0x4E };
    n = build_arm_req(2, I2C_INT_EDGE_FALLING, I2C_INT_PULL_UP, 0x5D, 400000U, 0U, 0U,
                      wreg, 2, 41, NULL, 0, 512);
    dispatch(n, 512);
    assert(rsp[2] == BRIDGE_WRONG_ROLE && !i2c_int_is_armed());
    fake_port_state.config.role = BRIDGE_MASTER;

    /* Bad parameters rejected cleanly. */
    n = build_arm_req(3, I2C_INT_EDGE_NONE, I2C_INT_PULL_UP, 0x5D, 400000U, 0U, 0U,
                      wreg, 2, 41, NULL, 0, 512);
    dispatch(n, 512);
    assert(rsp[2] == BRIDGE_BAD_REQUEST);

    n = build_arm_req(4, I2C_INT_EDGE_FALLING, I2C_INT_PULL_UP, 0x05, 400000U, 0U, 0U,
                      wreg, 2, 41, NULL, 0, 512);
    dispatch(n, 512);
    assert(rsp[2] == BRIDGE_BAD_REQUEST);

    n = build_arm_req(5, I2C_INT_EDGE_FALLING, I2C_INT_PULL_UP, 0x5D, 400000U, 0U, 0U,
                      wreg, 2, 0, NULL, 0, 512);
    dispatch(n, 512);
    assert(rsp[2] == BRIDGE_BAD_REQUEST);
}

static void test_gt911_two_phase_and_mutual_exclusion(void)
{
    fake_i2c_reset();
    i2c_int_init();

    const uint8_t wr[2] = { 0x81, 0x4E };
    const uint8_t pw[3] = { 0x81, 0x4E, 0x00 };
    uint32_t n = build_arm_req(10, I2C_INT_EDGE_FALLING, I2C_INT_PULL_UP, 0x5D,
                               400000U, 5000U, I2C_INT_CFG_FLAG_INITIAL_READ,
                               wr, 2, 41, pw, 3, 512);
    dispatch(n, 512);
    assert(bridge_protocol_poll(&p) && rsp[2] == BRIDGE_OK && p.response_len == 40);
    assert(rsp[10] == 1 && i2c_int_is_armed());
    assert(i2c_int_fake_enabled && i2c_int_fake_pull == I2C_INT_PULL_UP);

    /* Initial read should already be queued on CH0 Phase 1. */
    assert(fake_log_count == 1U && fake_xfer_active);
    assert(fake_log[0].xfer.address == 0x5D && fake_log[0].xfer.write_len == 2 &&
           fake_log[0].xfer.read_len == 41 && memcmp(fake_log[0].write_copy, wr, 2) == 0);

    /* Mutual exclusion while armed: manual I2C/probe/recover/config rejected; state allowed. */
    n = build_req(0x10, 11, 1, 1, 512);
    req[2] = 0x50;
    dispatch(n, 512);
    assert(rsp[2] == BRIDGE_BAD_REQUEST && fake_log_count == 1U);

    n = build_req(0x17, 12, 4, 4, 64);
    req[9] = 0x5D;
    dispatch(n, 64);
    assert(rsp[2] == BRIDGE_BUSY);

    n = build_req(0x18, 13, 4, 8, 64);
    dispatch(n, 64);
    assert(rsp[2] == BRIDGE_BUSY);

    n = build_req(0x13, 14, 4, 40, 64);
    dispatch(n, 64);
    assert(rsp[2] == BRIDGE_OK);

    /* Complete Phase 1 -> Phase 2 clear-flag write launches automatically. */
    fake_next_result = (bridge_result_t){ BRIDGE_OK, 0U };
    fake_xfer_done = true;
    i2c_int_poll();
    assert(fake_log_count == 2U && fake_xfer_active);
    assert(fake_log[1].xfer.write_len == 3 && fake_log[1].xfer.read_len == 0 &&
           memcmp(fake_log[1].write_copy, pw, 3) == 0);

    /* Complete Phase 2 -> record pushed to ring buffer. */
    fake_xfer_done = true;
    i2c_int_poll();
    assert(!fake_xfer_active);

    /* Bounced rising edge ignored (falling-only config). */
    i2c_int_fake_fire_edge(2000ULL, true);
    i2c_int_poll();
    assert(fake_log_count == 2U);

    /* Falling edge within 5000 us min_interval debounced after first IRQ. */
    i2c_int_fake_fire_edge(3000ULL, false);
    i2c_int_poll();
    assert(fake_log_count == 3U && fake_xfer_active);
    fake_xfer_done = true;
    i2c_int_poll(); /* phase 1 -> phase 2 */
    fake_xfer_done = true;
    i2c_int_poll(); /* phase 2 -> ring */
    assert(fake_log_count == 4U);

    /* Within 5000 us of t=3000: t=7999 must be ignored! */
    i2c_int_fake_fire_edge(7999ULL, false);
    i2c_int_poll();
    assert(fake_log_count == 4U);

    /* At t=8000 (diff == 5000): accepted! Let Phase 2 NACK to verify POST_ERR keeps Phase 1 data. */
    i2c_int_fake_fire_edge(8000ULL, false);
    i2c_int_poll();
    assert(fake_log_count == 5U);
    fake_xfer_done = true;
    i2c_int_poll(); /* starts phase 2 */
    fake_next_result = (bridge_result_t){ BRIDGE_NACK, 2003U };
    fake_xfer_done = true;
    i2c_int_poll();
    assert(fake_log_count == 6U);

    /* Read all 3 records. */
    n = build_req(CMD_I2C_INT_READ, 15, 4, 16 + 1024, 512);
    req[8] = 0; req[9] = 0; put16(req + 10, 1024);
    dispatch(n, 512);
    assert(bridge_protocol_poll(&p) && rsp[2] == BRIDGE_OK);
    assert(get16(rsp + 8) == 3 && get16(rsp + 10) == 0 && get16(rsp + 12) == 3U * (20U + 41U));
    assert(get32(rsp + 16) == 2U); /* irq_count = 2 (initial read didn't hit ISR) */

    const uint8_t *r0 = rsp + 24;
    assert(get32(r0) == 1U && r0[12] == BRIDGE_OK && r0[13] == I2C_INT_REC_FLAG_INITIAL &&
           get16(r0 + 14) == 41U && memcmp(r0 + 20, fake_read_pattern, 41) == 0);
    const uint8_t *r1 = r0 + 61;
    assert(get32(r1) == 2U && get64(r1 + 4) == 3000ULL && r1[12] == BRIDGE_OK && r1[13] == 0);
    const uint8_t *r2 = r1 + 61;
    assert(get32(r2) == 3U && get64(r2 + 4) == 8000ULL && r2[12] == BRIDGE_NACK &&
           r2[13] == I2C_INT_REC_FLAG_POST_ERR && get16(r2 + 14) == 41U && get32(r2 + 16) == 2003U);
}

static void test_both_edges_busy_latch_and_64b_pad(void)
{
    fake_i2c_reset();
    i2c_int_init();

    const uint8_t wr[1] = { 0x02 };
    /* read_len = 20 -> rec size = 40; with 16B header + 8B USB hdr = 64B (triggers +1 zero pad!) */
    uint32_t n = build_arm_req(20, I2C_INT_EDGE_BOTH, I2C_INT_PULL_NONE, 0x38,
                               400000U, 0U, 0U, wr, 1, 20, NULL, 0, 64);
    dispatch(n, 64);
    assert(rsp[2] == BRIDGE_OK);

    /* Fire falling edge while idle, start transfer, then fire rising edge while busy. */
    i2c_int_fake_fire_edge(10000ULL, false);
    i2c_int_poll();
    assert(fake_log_count == 1U && fake_xfer_active);

    i2c_int_fake_fire_edge(11000ULL, true);
    fake_next_result = (bridge_result_t){ BRIDGE_OK, 0U };
    fake_xfer_done = true;
    i2c_int_poll(); /* pushes first, idle */
    i2c_int_poll(); /* picks up latched rising edge immediately */
    assert(fake_log_count == 2U && fake_xfer_active);
    fake_xfer_done = true;
    i2c_int_poll();

    /* Read exactly 1 record (max_bytes = 40) -> unpadded = 8 + 16 + 40 = 64 -> padded = 65! */
    n = build_req(CMD_I2C_INT_READ, 21, 4, 16 + 40, 64);
    req[8] = 0; req[9] = 0; put16(req + 10, 40);
    dispatch(n, 64);
    assert(rsp[2] == BRIDGE_OK && p.response_len == 65U && rsp[64] == 0U);
    assert(get16(rsp + 8) == 1U && get16(rsp + 10) == 1U && get16(rsp + 12) == 40U);
    assert((rsp[24 + 13] & I2C_INT_REC_FLAG_RISING) == 0U);

    /* Test async disarm while a transfer is in flight! */
    i2c_int_fake_fire_edge(12000ULL, false);
    i2c_int_poll();
    assert(fake_xfer_active);

    n = build_disarm_req(22, 64);
    dispatch(n, 64);
    assert(!bridge_protocol_poll(&p)); /* Waiting for in-flight I2C STOP */
    assert(!i2c_int_fake_enabled);

    fake_xfer_done = true;
    assert(bridge_protocol_poll(&p) && rsp[2] == BRIDGE_OK && rsp[10] == 0U);
    assert(!i2c_int_is_armed());

    /* Manual transfer allowed again after disarm. */
    n = build_req(0x10, 23, 1, 1, 512);
    req[2] = 0x38;
    dispatch(n, 512);
    assert(fake_xfer_active);
    fake_xfer_done = true;
    assert(bridge_protocol_poll(&p) && rsp[2] == BRIDGE_OK);
}

static void test_ring_overflow_clear_and_abort(void)
{
    fake_i2c_reset();
    i2c_int_init();

    const uint8_t wr[1] = { 0x00 };
    uint32_t n = build_arm_req(30, I2C_INT_EDGE_FALLING, I2C_INT_PULL_DOWN, 0x15,
                               100000U, 0U, 0U, wr, 1, 200, NULL, 0, 512);
    dispatch(n, 512);
    assert(rsp[2] == BRIDGE_OK);

    /* Each record is 220 B; 8192 / 220 = 37 fit, 38th drops. */
    for (unsigned i = 0; i < 40U; ++i) {
        i2c_int_fake_fire_edge(20000ULL + i * 100ULL, false);
        i2c_int_poll();
        fake_next_result = (bridge_result_t){ BRIDGE_OK, 0U };
        fake_xfer_done = true;
        i2c_int_poll();
    }

    n = build_req(CMD_I2C_INT_STATUS, 31, 4, 32, 512);
    dispatch(n, 512);
    assert(rsp[2] == BRIDGE_OK);
    assert(get32(rsp + 16) == 40U);  /* irq_count */
    assert(get32(rsp + 20) == 40U);  /* completed_count (all 40 I2C reads succeeded) */
    assert(get32(rsp + 28) == 3U);   /* dropped_count (3 overflowed the 8 KiB ring) */
    assert(get16(rsp + 32) == 37U);  /* queued_records */

    /* Clear resets queue & counters without disarming. */
    n = build_req(CMD_I2C_INT_CLEAR, 32, 4, 0, 512);
    dispatch(n, 512);
    assert(rsp[2] == BRIDGE_OK && i2c_int_is_armed());

    n = build_req(CMD_I2C_INT_STATUS, 33, 4, 32, 512);
    dispatch(n, 512);
    assert(rsp[10] == 1 && get32(rsp + 16) == 0U && get16(rsp + 32) == 0U);

    i2c_int_abort();
    assert(!i2c_int_is_armed() && !i2c_int_fake_enabled);
}

int main(void)
{
    test_caps_and_validation();
    test_gt911_two_phase_and_mutual_exclusion();
    test_both_edges_busy_latch_and_64b_pad();
    test_ring_overflow_clear_and_abort();
    puts("PASS i2c_int: PZ06 edge IRQ, GT911 2-phase, debounce, ring, 64B pad, mutual exclusion");
    return 0;
}
