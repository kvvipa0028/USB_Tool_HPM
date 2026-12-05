# Copyright (c) 2026 赵建智
# SPDX-License-Identifier: MIT

cmake_minimum_required(VERSION 3.13)

set(CONFIG_CHERRYUSB 1)
set(CONFIG_CHERRYUSB_DEVICE 1)
set(CONFIG_USB_DEVICE 1)

option(USB_I2C_BOOTLOADER_SLOT "Build Slot-A DFU image at 0x80040000 for USB bootloader" OFF)
set(USB_I2C_FW_PATCH "0" CACHE STRING "Firmware patch number (0.7.<patch>)")
if(USB_I2C_BOOTLOADER_SLOT)
    set(HPM_BUILD_TYPE "flash_dfu" CACHE STRING "" FORCE)
endif()

if(BOARD STREQUAL "hpm6360")
    set(BOARD "hpm6300evk" CACHE STRING "" FORCE)
endif()

if(BOARD STREQUAL "hpm6260" OR BOARD STREQUAL "hpm6200evk")
    set(USB_I2C_MCU_SLUG "hpm6260")
else()
    set(USB_I2C_MCU_SLUG "hpm6360")
endif()

if(NOT APP_NAME)
    if(USB_I2C_BOOTLOADER_SLOT)
        set(APP_NAME "usb_i2c_${USB_I2C_MCU_SLUG}_slot")
    else()
        set(APP_NAME "usb_i2c_${USB_I2C_MCU_SLUG}")
    endif()
endif()

if(NOT DEFINED BOARD_SEARCH_PATH OR BOARD_SEARCH_PATH STREQUAL "")
    set(BOARD_SEARCH_PATH "${CMAKE_CURRENT_LIST_DIR}/../sdk_boards" CACHE PATH "" FORCE)
endif()
if((BOARD STREQUAL "hpm6260" OR BOARD STREQUAL "hpm6200evk") AND
   (NOT DEFINED NONCACHEABLE_RAM_SIZE OR NONCACHEABLE_RAM_SIZE STREQUAL ""))
    set(NONCACHEABLE_RAM_SIZE "32K" CACHE STRING "" FORCE)
endif()

find_package(hpm-sdk REQUIRED HINTS $ENV{HPM_SDK_BASE})

project(usb_i2c)

if(HPM_SOC_SERIES STREQUAL "HPM6200")
    set(USB_I2C_TARGET_ID 2U)
else()
    set(USB_I2C_TARGET_ID 1U)
endif()

if(USB_I2C_BOOTLOADER_SLOT)
    sdk_ld_options(-Wl,--defsym=_dfu_bl_length=0x40000)
    target_compile_definitions(app PRIVATE
        USB_I2C_BOOT_MODE=2U
        USB_I2C_FW_PATCH=${USB_I2C_FW_PATCH}U
        UBT_TARGET_CURRENT=${USB_I2C_TARGET_ID})
else()
    target_compile_definitions(app PRIVATE
        USB_I2C_BOOT_MODE=0U
        USB_I2C_FW_PATCH=${USB_I2C_FW_PATCH}U
        UBT_TARGET_CURRENT=${USB_I2C_TARGET_ID})
endif()

set(BRIDGE_I2C_FEEDBACK_DELAY_NS "0" CACHE STRING
    "Characterized CH0 master SCL feedback delay in ns (10-400 kHz; 0 disables calibration)")
if(NOT BRIDGE_I2C_FEEDBACK_DELAY_NS MATCHES "^(0|[1-9][0-9]*)$" OR
   BRIDGE_I2C_FEEDBACK_DELAY_NS GREATER 1000)
    message(FATAL_ERROR "BRIDGE_I2C_FEEDBACK_DELAY_NS must be an integer from 0 to 1000")
endif()
target_compile_definitions(app PRIVATE
    BRIDGE_I2C_FEEDBACK_DELAY_NS=${BRIDGE_I2C_FEEDBACK_DELAY_NS}U)

include(cmake/cherryusb_msos.cmake)

# reuse the SDK's shared cherryusb config header
sdk_inc($ENV{HPM_SDK_BASE}/samples/cherryusb/config)
sdk_app_inc(src)
sdk_app_inc(../common)
sdk_app_inc(../boards/common)
sdk_app_src(src/main.c)
sdk_app_src(src/usb_desc.c)
sdk_app_src(src/usb_i2c.c)
sdk_app_src(src/bridge_protocol.c)
sdk_app_src(src/i2c_port.c)
sdk_app_src(src/i2c_int.c)
sdk_app_src(src/multibus.c)
sdk_app_src(src/io_uart.c)
sdk_app_src(../boards/common/multibus_board.c)
sdk_app_src(../boards/common/i2c_int_board.c)
sdk_app_src(../boards/common/io_board.c)
sdk_app_src(../common/i2c_timing.c)
sdk_app_src(../common/i2c_table.c)
sdk_app_src(../common/i2c_recovery.c)
sdk_app_src(../common/pwm_capture.c)
sdk_app_src(../boards/common/i2c_board.c)
sdk_app_src(../boards/common/boot_board.c)
sdk_app_src(../common/sha256.c)
sdk_app_src(../common/aes128.c)
sdk_app_src(../common/ed25519.c)
sdk_app_src(../common/boot_image.c)
sdk_app_src(../common/boot_proto.c)
generate_ide_projects()
