#include "i2c_int.h"
#include "i2c_int_hw.h"
#include "i2c_port.h"
#include <string.h>

enum {
    ST_IDLE = 0,
    ST_PHASE1_READ = 1,
    ST_PHASE2_POST = 2,
};

/* Applied configuration (single-channel CH0). */
static bool s_armed;
static bool s_stopping;
static uint8_t s_edge_mode;
static uint8_t s_pull;
static uint8_t s_slave_addr;
static uint8_t s_write_len;
static uint8_t s_post_write_len;
static uint16_t s_read_len;
static uint32_t s_speed_hz;
static uint32_t s_min_interval_us;
static uint8_t s_write_buf[I2C_INT_MAX_WRITE];
static uint8_t s_post_write_buf[I2C_INT_MAX_POST_WRITE];

/* Active I2C transfer state (main loop only). */
static uint8_t s_state;
static uint64_t s_active_ts_us;
static uint8_t s_active_flags;
static uint8_t s_work_read_buf[I2C_INT_MAX_READ];
static bool s_initial_pending;
static uint64_t s_initial_ts_us;

/* ISR-to-main-loop mailbox (protected via i2c_int_hw_irq_lock/unlock). */
static volatile bool s_isr_pending;
static volatile uint64_t s_isr_pending_ts_us;
static volatile uint8_t s_isr_pending_flags;
static volatile bool s_has_last_irq;
static volatile uint64_t s_last_irq_ts_us;
static volatile uint32_t s_irq_count;
static volatile uint32_t s_isr_drops;

/* Main-loop statistics and FIFO ring buffer. */
static uint32_t s_completed_count;
static uint32_t s_error_count;
static uint32_t s_ring_drops;
static uint32_t s_record_seq;
static uint8_t s_last_status;
static uint32_t s_last_hpm_stat;

static uint8_t s_ring[I2C_INT_RING_BYTES];
static uint16_t s_ring_head;
static uint16_t s_ring_tail;
static uint16_t s_ring_used;
static uint16_t s_queued_records;

static uint16_t get16(const uint8_t *b)
{
    return (uint16_t)(b[0] | ((uint16_t)b[1] << 8));
}

static uint32_t get32(const uint8_t *b)
{
    return (uint32_t)get16(b) | ((uint32_t)get16(b + 2) << 16);
}

static void put16(uint8_t *b, uint16_t n)
{
    b[0] = (uint8_t)n;
    b[1] = (uint8_t)(n >> 8);
}

static void put32(uint8_t *b, uint32_t n)
{
    put16(b, (uint16_t)n);
    put16(b + 2, (uint16_t)(n >> 16));
}

static void put64(uint8_t *b, uint64_t n)
{
    put32(b, (uint32_t)n);
    put32(b + 4, (uint32_t)(n >> 32));
}

static bool zeros(const uint8_t *b, unsigned len)
{
    for (unsigned i = 0; i < len; ++i) {
        if (b[i]) return false;
    }
    return true;
}

static void ring_copy_in(uint16_t off, const uint8_t *src, uint16_t n)
{
    for (uint16_t i = 0; i < n; ++i) {
        s_ring[(uint16_t)((off + i) % I2C_INT_RING_BYTES)] = src[i];
    }
}

static void ring_copy_out(uint16_t off, uint8_t *dst, uint16_t n)
{
    for (uint16_t i = 0; i < n; ++i) {
        dst[i] = s_ring[(uint16_t)((off + i) % I2C_INT_RING_BYTES)];
    }
}

static uint16_t ring_get16_at(uint16_t off)
{
    uint8_t lo = s_ring[(uint16_t)(off % I2C_INT_RING_BYTES)];
    uint8_t hi = s_ring[(uint16_t)((off + 1U) % I2C_INT_RING_BYTES)];
    return (uint16_t)(lo | ((uint16_t)hi << 8));
}

static void ring_clear_all(void)
{
    s_ring_head = 0U;
    s_ring_tail = 0U;
    s_ring_used = 0U;
    s_queued_records = 0U;
    s_completed_count = 0U;
    s_error_count = 0U;
    s_ring_drops = 0U;
    s_last_status = BRIDGE_OK;
    s_last_hpm_stat = 0U;
    memset(s_ring, 0, sizeof(s_ring));

    i2c_int_hw_irq_lock();
    s_irq_count = 0U;
    s_isr_drops = 0U;
    i2c_int_hw_irq_unlock();
}

static void ring_push_record(uint64_t ts_us, uint8_t status, uint8_t flags,
                             uint32_t hpm_stat, uint16_t data_len, const uint8_t *data)
{
    uint16_t rec_total = (uint16_t)(I2C_INT_REC_HDR + data_len);
    ++s_record_seq;
    s_last_status = status;
    s_last_hpm_stat = hpm_stat;
    if ((uint32_t)s_ring_used + rec_total > I2C_INT_RING_BYTES) {
        ++s_ring_drops;
        return;
    }
    uint8_t hdr[I2C_INT_REC_HDR];
    put32(hdr, s_record_seq);
    put64(hdr + 4, ts_us);
    hdr[12] = status;
    hdr[13] = flags;
    put16(hdr + 14, data_len);
    put32(hdr + 16, hpm_stat);
    ring_copy_in(s_ring_tail, hdr, I2C_INT_REC_HDR);
    if (data_len && data) {
        ring_copy_in((uint16_t)((s_ring_tail + I2C_INT_REC_HDR) % I2C_INT_RING_BYTES),
                     data, data_len);
    }
    s_ring_tail = (uint16_t)((s_ring_tail + rec_total) % I2C_INT_RING_BYTES);
    s_ring_used = (uint16_t)(s_ring_used + rec_total);
    ++s_queued_records;
}

static void encode_status(uint8_t *out)
{
    uint32_t irq_cnt = 0U;
    uint32_t isr_drops = 0U;
    i2c_int_hw_irq_lock();
    irq_cnt = s_irq_count;
    isr_drops = s_isr_drops;
    i2c_int_hw_irq_unlock();

    memset(out, 0, 32);
    out[0] = 1U;
    out[1] = 0U;
    out[2] = s_armed ? 1U : 0U;
    out[3] = i2c_int_hw_read_level() ? 1U : 0U;
    out[4] = s_edge_mode;
    out[5] = s_pull;
    out[6] = s_slave_addr;
    out[7] = s_last_status;
    put32(out + 8, irq_cnt);
    put32(out + 12, s_completed_count);
    put32(out + 16, s_error_count);
    put32(out + 20, s_ring_drops + isr_drops);
    put16(out + 24, s_queued_records);
    put16(out + 26, s_ring_used);
    put32(out + 28, s_last_hpm_stat);
}

static bool take_pending_trigger(uint64_t *ts_us, uint8_t *flags)
{
    if (s_initial_pending) {
        s_initial_pending = false;
        *ts_us = s_initial_ts_us;
        *flags = I2C_INT_REC_FLAG_INITIAL;
        return true;
    }
    bool got = false;
    i2c_int_hw_irq_lock();
    if (s_isr_pending) {
        *ts_us = s_isr_pending_ts_us;
        *flags = s_isr_pending_flags;
        s_isr_pending = false;
        s_isr_pending_flags = 0U;
        got = true;
    }
    i2c_int_hw_irq_unlock();
    return got;
}

static void start_phase1(uint64_t ts_us, uint8_t flags)
{
    s_active_ts_us = ts_us;
    s_active_flags = flags;
    bridge_transfer_t xfer = {
        .port = 0U,
        .address = s_slave_addr,
        .write_len = s_write_len,
        .read_len = s_read_len,
        .speed_hz = s_speed_hz,
        .write_data = s_write_len ? s_write_buf : NULL,
        .read_data = s_work_read_buf,
        .probe = false,
    };
    uint8_t st = bridge_port_transfer_validate(&xfer);
    if (st != BRIDGE_OK) {
        ++s_error_count;
        ring_push_record(s_active_ts_us, st, s_active_flags, 0U, 0U, NULL);
        s_state = ST_IDLE;
        return;
    }
    bridge_port_transfer_start(&xfer);
    s_state = ST_PHASE1_READ;
}

static void start_phase2(void)
{
    bridge_transfer_t xfer = {
        .port = 0U,
        .address = s_slave_addr,
        .write_len = s_post_write_len,
        .read_len = 0U,
        .speed_hz = s_speed_hz,
        .write_data = s_post_write_buf,
        .read_data = NULL,
        .probe = false,
    };
    uint8_t st = bridge_port_transfer_validate(&xfer);
    if (st != BRIDGE_OK) {
        ++s_error_count;
        ring_push_record(s_active_ts_us, st,
                         (uint8_t)(s_active_flags | I2C_INT_REC_FLAG_POST_ERR),
                         0U, s_read_len, s_work_read_buf);
        s_state = ST_IDLE;
        return;
    }
    bridge_port_transfer_start(&xfer);
    s_state = ST_PHASE2_POST;
}

void i2c_int_on_edge_isr(uint64_t timestamp_us, bool rising)
{
    if (!s_armed) {
        return;
    }
    if (s_min_interval_us && s_has_last_irq) {
        if (timestamp_us >= s_last_irq_ts_us &&
            (timestamp_us - s_last_irq_ts_us) < s_min_interval_us) {
            return;
        }
    }
    s_has_last_irq = true;
    s_last_irq_ts_us = timestamp_us;
    ++s_irq_count;

    uint8_t flags = rising ? I2C_INT_REC_FLAG_RISING : 0U;
    if (s_isr_pending) {
        ++s_isr_drops;
        flags |= I2C_INT_REC_FLAG_COALESCED;
    }
    s_isr_pending_ts_us = timestamp_us;
    s_isr_pending_flags = flags;
    s_isr_pending = true;
}

void i2c_int_init(void)
{
    i2c_int_hw_init();
    s_armed = false;
    s_stopping = false;
    s_edge_mode = I2C_INT_EDGE_NONE;
    s_pull = I2C_INT_PULL_NONE;
    s_slave_addr = 0U;
    s_write_len = 0U;
    s_post_write_len = 0U;
    s_read_len = 0U;
    s_speed_hz = 100000U;
    s_min_interval_us = 0U;
    s_state = ST_IDLE;
    s_initial_pending = false;
    s_isr_pending = false;
    s_has_last_irq = false;
    s_record_seq = 0U;
    ring_clear_all();
}

void i2c_int_abort(void)
{
    i2c_int_hw_configure(false, I2C_INT_EDGE_NONE, I2C_INT_PULL_NONE);
    i2c_int_hw_irq_lock();
    s_isr_pending = false;
    s_isr_pending_flags = 0U;
    s_has_last_irq = false;
    i2c_int_hw_irq_unlock();

    s_armed = false;
    s_stopping = false;
    s_edge_mode = I2C_INT_EDGE_NONE;
    s_pull = I2C_INT_PULL_NONE;
    s_initial_pending = false;
    s_state = ST_IDLE;
}

bool i2c_int_is_armed(void)
{
    return s_armed || s_stopping || s_state != ST_IDLE;
}

void i2c_int_poll(void)
{
    if (s_state == ST_PHASE1_READ) {
        bridge_result_t res;
        if (!bridge_port_transfer_result(0U, &res)) {
            return;
        }
        if (res.status != BRIDGE_OK) {
            ++s_error_count;
            ring_push_record(s_active_ts_us, res.status, s_active_flags,
                             res.hpm_status, 0U, NULL);
            s_state = ST_IDLE;
            if (s_stopping) s_stopping = false;
            return;
        }
        if (s_post_write_len > 0U) {
            start_phase2();
            return;
        }
        ++s_completed_count;
        ring_push_record(s_active_ts_us, BRIDGE_OK, s_active_flags, 0U,
                         s_read_len, s_work_read_buf);
        s_state = ST_IDLE;
        if (s_stopping) s_stopping = false;
        return;
    }

    if (s_state == ST_PHASE2_POST) {
        bridge_result_t res;
        if (!bridge_port_transfer_result(0U, &res)) {
            return;
        }
        if (res.status != BRIDGE_OK) {
            ++s_error_count;
            ring_push_record(s_active_ts_us, res.status,
                             (uint8_t)(s_active_flags | I2C_INT_REC_FLAG_POST_ERR),
                             res.hpm_status, s_read_len, s_work_read_buf);
        } else {
            ++s_completed_count;
            ring_push_record(s_active_ts_us, BRIDGE_OK, s_active_flags, 0U,
                             s_read_len, s_work_read_buf);
        }
        s_state = ST_IDLE;
        if (s_stopping) s_stopping = false;
        return;
    }

    if (s_stopping) {
        s_stopping = false;
        return;
    }
    if (!s_armed) {
        return;
    }
    uint64_t ts = 0ULL;
    uint8_t flags = 0U;
    if (take_pending_trigger(&ts, &flags)) {
        start_phase1(ts, flags);
    }
}

uint8_t i2c_int_start(uint8_t cmd, const uint8_t *b, uint16_t wlen, uint16_t rlen,
                      uint8_t *out, uint16_t *out_len, uint32_t *detail)
{
    *out_len = 0U;
    *detail = 0U;

    if (cmd == CMD_I2C_INT_CAPS) {
        if (wlen != 0U || rlen != 24U) return BRIDGE_BAD_REQUEST;
        memset(out, 0, 24);
        out[0] = 1U;
        out[1] = BRIDGE_PORT_COUNT;
        out[2] = 0x07U; /* falling | rising | both */
        out[3] = 0x07U; /* none | up | down */
        out[4] = 0x03U; /* post_write | min_interval_us */
        out[5] = I2C_INT_MAX_WRITE;
        out[6] = I2C_INT_MAX_POST_WRITE;
        out[7] = 0U;
        put16(out + 8, I2C_INT_MAX_READ);
        put16(out + 10, I2C_INT_RING_BYTES);
        put32(out + 12, 10000U);
        put32(out + 16, 1000000U);
        memcpy(out + 20, "PZ06", 4);
        *out_len = 24U;
        return BRIDGE_OK;
    }

    if (cmd == CMD_I2C_INT_CONFIG) {
        if (wlen < 24U || rlen != 32U) return BRIDGE_BAD_REQUEST;
        uint8_t version = b[0];
        uint8_t port = b[1];
        uint8_t enable = b[2];
        uint8_t edge_mode = b[3];
        uint8_t pull = b[4];
        uint8_t addr = b[5];
        uint8_t write_len = b[6];
        uint8_t post_len = b[7];
        uint16_t read_len = get16(b + 8);
        uint16_t flags = get16(b + 10);
        uint32_t speed_hz = get32(b + 12);
        uint32_t min_interval_us = get32(b + 16);
        uint32_t reserved = get32(b + 20);

        if (version != 1U || port >= BRIDGE_PORT_COUNT || enable > 1U ||
            pull > I2C_INT_PULL_DOWN || write_len > I2C_INT_MAX_WRITE ||
            post_len > I2C_INT_MAX_POST_WRITE || read_len > I2C_INT_MAX_READ ||
            (flags & ~(I2C_INT_CFG_FLAG_INITIAL_READ | I2C_INT_CFG_FLAG_CLEAR_ON_ARM)) != 0U ||
            min_interval_us > I2C_INT_MAX_INTERVAL_US || reserved != 0U) {
            return BRIDGE_BAD_REQUEST;
        }
        if (wlen != (uint16_t)(24U + write_len + post_len)) {
            return BRIDGE_BAD_REQUEST;
        }

        if (enable == 0U) {
            if (edge_mode > I2C_INT_EDGE_BOTH || write_len != 0U || post_len != 0U) {
                return BRIDGE_BAD_REQUEST;
            }
            if (addr != 0U && (addr < 0x08U || addr > 0x77U)) {
                return BRIDGE_BAD_REQUEST;
            }
            if (speed_hz != 0U && (speed_hz < 10000U || speed_hz > 1000000U)) {
                return BRIDGE_BAD_REQUEST;
            }
            i2c_int_hw_configure(false, I2C_INT_EDGE_NONE, I2C_INT_PULL_NONE);
            i2c_int_hw_irq_lock();
            s_isr_pending = false;
            s_isr_pending_flags = 0U;
            s_has_last_irq = false;
            i2c_int_hw_irq_unlock();
            s_initial_pending = false;
            s_armed = false;
            s_edge_mode = I2C_INT_EDGE_NONE;
            s_pull = I2C_INT_PULL_NONE;
            if (s_state != ST_IDLE) {
                s_stopping = true;
                return I2C_INT_PENDING;
            }
            encode_status(out);
            *out_len = 32U;
            return BRIDGE_OK;
        }

        /* enable == 1 */
        if (edge_mode < I2C_INT_EDGE_FALLING || edge_mode > I2C_INT_EDGE_BOTH ||
            addr < 0x08U || addr > 0x77U || read_len == 0U ||
            speed_hz < 10000U || speed_hz > 1000000U) {
            return BRIDGE_BAD_REQUEST;
        }
        if (i2c_int_is_armed()) {
            return BRIDGE_BUSY;
        }
        bridge_port_state_t ps;
        bridge_port_state(0U, &ps);
        if (ps.config.role != BRIDGE_MASTER) {
            return BRIDGE_WRONG_ROLE;
        }
        if (ps.activity != 0U) {
            return BRIDGE_BUSY;
        }

        bridge_transfer_t check = {
            .port = 0U,
            .address = addr,
            .write_len = write_len,
            .read_len = read_len,
            .speed_hz = speed_hz,
            .write_data = write_len ? (b + 24) : NULL,
            .read_data = s_work_read_buf,
            .probe = false,
        };
        uint8_t vst = bridge_port_transfer_validate(&check);
        if (vst != BRIDGE_OK) {
            return vst;
        }

        if (flags & I2C_INT_CFG_FLAG_CLEAR_ON_ARM) {
            ring_clear_all();
        }

        s_edge_mode = edge_mode;
        s_pull = pull;
        s_slave_addr = addr;
        s_write_len = write_len;
        s_post_write_len = post_len;
        s_read_len = read_len;
        s_speed_hz = speed_hz;
        s_min_interval_us = min_interval_us;
        if (write_len) {
            memcpy(s_write_buf, b + 24, write_len);
        }
        if (post_len) {
            memcpy(s_post_write_buf, b + 24 + write_len, post_len);
        }
        s_last_status = BRIDGE_OK;
        s_last_hpm_stat = 0U;

        i2c_int_hw_irq_lock();
        s_isr_pending = false;
        s_isr_pending_flags = 0U;
        s_has_last_irq = false;
        i2c_int_hw_irq_unlock();

        s_armed = true;
        i2c_int_hw_configure(true, s_edge_mode, s_pull);
        if (flags & I2C_INT_CFG_FLAG_INITIAL_READ) {
            s_initial_pending = true;
            s_initial_ts_us = i2c_int_hw_now_us();
            i2c_int_poll();
        }
        encode_status(out);
        *out_len = 32U;
        return BRIDGE_OK;
    }

    if (cmd == CMD_I2C_INT_STATUS) {
        if (wlen != 4U || rlen != 32U || b[0] >= BRIDGE_PORT_COUNT || !zeros(b + 1, 3)) {
            return BRIDGE_BAD_REQUEST;
        }
        encode_status(out);
        *out_len = 32U;
        return BRIDGE_OK;
    }

    if (cmd == CMD_I2C_INT_READ) {
        if (wlen != 4U || b[0] >= BRIDGE_PORT_COUNT || b[1] != 0U) {
            return BRIDGE_BAD_REQUEST;
        }
        uint16_t max_bytes = get16(b + 2);
        if (max_bytes == 0U || max_bytes > I2C_INT_READ_MAX_BYTES ||
            rlen != (uint16_t)(16U + max_bytes)) {
            return BRIDGE_BAD_REQUEST;
        }

        uint32_t irq_cnt = 0U;
        uint32_t isr_drops = 0U;
        i2c_int_hw_irq_lock();
        irq_cnt = s_irq_count;
        isr_drops = s_isr_drops;
        i2c_int_hw_irq_unlock();

        uint16_t count = 0U;
        uint16_t payload_bytes = 0U;
        while (s_queued_records > 0U && s_ring_used >= I2C_INT_REC_HDR) {
            uint16_t data_len = ring_get16_at((uint16_t)(s_ring_head + 14U));
            uint16_t rec_total = (uint16_t)(I2C_INT_REC_HDR + data_len);
            if (data_len > I2C_INT_MAX_READ || rec_total > s_ring_used) {
                /* Guard against impossible corruption. */
                break;
            }
            if ((uint32_t)payload_bytes + rec_total > max_bytes) {
                break;
            }
            ring_copy_out(s_ring_head, out + 16U + payload_bytes, rec_total);
            s_ring_head = (uint16_t)((s_ring_head + rec_total) % I2C_INT_RING_BYTES);
            s_ring_used = (uint16_t)(s_ring_used - rec_total);
            --s_queued_records;
            payload_bytes = (uint16_t)(payload_bytes + rec_total);
            ++count;
        }

        put16(out, count);
        put16(out + 2, s_queued_records);
        put16(out + 4, payload_bytes);
        out[6] = s_armed ? 1U : 0U;
        out[7] = i2c_int_hw_read_level() ? 1U : 0U;
        put32(out + 8, irq_cnt);
        put32(out + 12, s_ring_drops + isr_drops);
        *out_len = (uint16_t)(16U + payload_bytes);
        return BRIDGE_OK;
    }

    if (cmd == CMD_I2C_INT_CLEAR) {
        if (wlen != 4U || rlen != 0U || b[0] >= BRIDGE_PORT_COUNT || !zeros(b + 1, 3)) {
            return BRIDGE_BAD_REQUEST;
        }
        ring_clear_all();
        return BRIDGE_OK;
    }

    return BRIDGE_BAD_REQUEST;
}

bool i2c_int_result(uint8_t *out, uint16_t *out_len, uint8_t *status, uint32_t *detail)
{
    *detail = 0U;
    i2c_int_poll();
    if (s_state != ST_IDLE || s_stopping) {
        return false;
    }
    encode_status(out);
    *out_len = 32U;
    *status = BRIDGE_OK;
    return true;
}
