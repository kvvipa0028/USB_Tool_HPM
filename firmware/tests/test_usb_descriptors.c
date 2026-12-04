#include "usbd_core.h"
#include "hpm_romapi.h"
#include "usb_i2c.h"
#include <assert.h>
#include <stdio.h>

static uint32_t uid_word(uint32_t index) { return index; }
static const struct test_otp_driver otp = { uid_word };
const struct test_rom_api test_rom_api = { &otp };

static uint16_t le16(const uint8_t *p)
{
    return (uint16_t)((uint16_t)p[0] | ((uint16_t)p[1] << 8));
}
static uint32_t le32(const uint8_t *p)
{
    return (uint32_t)le16(p) | ((uint32_t)le16(p + 2) << 16);
}
static void utf16_equals(const uint8_t *p, const char *s)
{
    do { assert(p[0] == (uint8_t)*s && p[1] == 0); p += 2; } while (*s++);
}
static const uint8_t *request(uint8_t type, uint16_t index, uint32_t expected)
{
    struct usb_setup_packet s = { type, USB_I2C_WINUSB_VENDOR_CODE, 0, index, 65535 };
    uint8_t *p = NULL;
    uint32_t len = 0;
    assert(usb_i2c_msos_request(&s, &p, &len) == 0 && p && len == expected);
    return p;
}
int main(void)
{
    const struct usb_descriptor *d = &usb_i2c_descriptor;
    const char *guid = "{68A0B528-096A-4023-AE2D-EFB583CA10DF}";
    const uint8_t *p = d->device_descriptor_callback(USB_SPEED_HIGH);
    assert(p[0] == 18 && le16(p + 2) == 0x0210 && le16(p + 12) == 0x0101);
    assert(le16(p + 8) == 0x1209 && le16(p + 10) == 0x0001);
    assert(le16(d->device_quality_descriptor_callback(USB_SPEED_FULL) + 2) == le16(p + 2));
    usb_i2c_fill_serial();
    assert(strcmp(d->string_descriptor_callback(USB_SPEED_HIGH, 2), "usb_i2c") == 0);
    assert(strcmp(d->string_descriptor_callback(USB_SPEED_HIGH, 3),
                  "00000008000000090000000a0000000b") == 0);
    assert(strcmp(d->string_descriptor_callback(USB_SPEED_HIGH, 4),
                  "USB I2C bridge (HPM6360)") == 0);
    for (uint8_t speed = USB_SPEED_FULL; speed <= USB_SPEED_HIGH; ++speed) {
        const uint8_t *c = d->config_descriptor_callback(speed);
        const uint8_t *o = d->other_speed_descriptor_callback(speed);
        assert(le16(c + 2) == 32 && c[4] == 1 && c[13] == 2);
        assert(d->string_descriptor_callback(speed, c[17]) != NULL);
        assert(le16(c + 22) == (speed == USB_SPEED_HIGH ? 512 : 64));
        assert(le16(o + 22) == (speed == USB_SPEED_HIGH ? 64 : 512));
    }
    assert(d->string_descriptor_callback(USB_SPEED_HIGH, 5) == NULL);
    p = d->msosv1_descriptor->string;
    assert(p[0] == 18 && p[1] == 3 && p[16] == USB_I2C_WINUSB_VENDOR_CODE && p[17] == 0);
    assert(memcmp(p + 2, "M\0S\0F\0T\0" "1\0" "0\0" "0\0", 14) == 0);
    p = request(0xc0, 4, 40);
    assert(le32(p) == 40 && le16(p + 4) == 0x0100 && le16(p + 6) == 4);
    assert(p[8] == 1 && p[16] == 0 && p[17] == 1 && memcmp(p + 18, "WINUSB\0", 8) == 0);
    p = request(0xc0, 5, 146);
    assert(request(0xc1, 5, 146) == p);
    assert(le32(p) == 146 && le16(p + 6) == 5 && le16(p + 8) == 1);
    assert(le32(p + 10) == 136 && le32(p + 14) == 7 && le16(p + 18) == 42);
    utf16_equals(p + 20, "DeviceInterfaceGUIDs");
    assert(le32(p + 62) == 80);
    utf16_equals(p + 66, guid);
    assert(p[144] == 0 && p[145] == 0);
    p = request(0xc0, 7, 162);
    assert(le16(p) == 10 && le16(p + 8) == 162 && le16(p + 10) == 20);
    assert(memcmp(p + 14, "WINUSB\0", 8) == 0);
    assert(le16(p + 30) == 132 && le16(p + 32) == 4 && le16(p + 34) == 7);
    utf16_equals(p + 38, "DeviceInterfaceGUIDs");
    assert(le16(p + 80) == 80);
    utf16_equals(p + 82, guid);
    assert(p[160] == 0 && p[161] == 0);
    const uint8_t *bos = d->bos_descriptor->string;
    assert(le16(bos + 2) == d->bos_descriptor->string_len && bos[4] == 1);
    assert(le16(bos + 29) == 162 && bos[31] == USB_I2C_WINUSB_VENDOR_CODE);
    /* Invalid direction/recipient/index/interface/page must not change the
     * response pointers, and in particular must not index property[65535]. */
    for (unsigned index = 0; index <= 8; ++index) {
        for (unsigned type = 0; type <= 255; ++type) {
            for (unsigned value = 0; value <= 65535; value = value ? 65536 : 65535) {
                struct usb_setup_packet s = { (uint8_t)type, USB_I2C_WINUSB_VENDOR_CODE,
                    (uint16_t)value, (uint16_t)index, 10 };
                uint8_t *data = NULL;
                uint32_t len = 123;
                bool valid = value == 0 && ((type == 0xc0 && (index == 4 || index == 5 || index == 7)) ||
                                             (type == 0xc1 && index == 5));
                int rc = usb_i2c_msos_request(&s, &data, &len);
                assert((rc == 0) == valid);
                if (!valid) assert(data == NULL && len == 123);
            }
        }
    }
    struct usb_setup_packet wrong_code = { 0xc0, 0x18, 0, 7, 10 };
    uint8_t *data = NULL;
    uint32_t len = 0;
    assert(usb_i2c_msos_request(&wrong_code, &data, &len) == -1);
    puts("USB descriptors and MS OS request boundaries passed");
    return 0;
}
