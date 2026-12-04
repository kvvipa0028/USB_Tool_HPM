#ifndef TEST_HPM_ROMAPI_H
#define TEST_HPM_ROMAPI_H
#include <stdint.h>
struct test_otp_driver { uint32_t (*read_from_shadow)(uint32_t); };
struct test_rom_api { const struct test_otp_driver *otp_driver_if; };
extern const struct test_rom_api test_rom_api;
#define ROM_API_TABLE_ROOT (&test_rom_api)
#endif
