cmake_minimum_required(VERSION 3.13)

set(CONFIG_CHERRYUSB 1)
set(CONFIG_CHERRYUSB_DEVICE 1)
set(CONFIG_USB_DEVICE 1)

if(BOARD STREQUAL "hpm6360")
    set(BOARD "hpm6300evk" CACHE STRING "" FORCE)
endif()

if(BOARD STREQUAL "hpm6260" OR BOARD STREQUAL "hpm6200evk")
    set(USB_I2C_MCU_SLUG "hpm6260")
else()
    set(USB_I2C_MCU_SLUG "hpm6360")
endif()

if(NOT APP_NAME)
    set(APP_NAME "usb_i2c_bootloader_${USB_I2C_MCU_SLUG}")
endif()

if(NOT DEFINED BOARD_SEARCH_PATH OR BOARD_SEARCH_PATH STREQUAL "")
    set(BOARD_SEARCH_PATH "${CMAKE_CURRENT_LIST_DIR}/../sdk_boards" CACHE PATH "" FORCE)
endif()
if((BOARD STREQUAL "hpm6260" OR BOARD STREQUAL "hpm6200evk") AND
   (NOT DEFINED NONCACHEABLE_RAM_SIZE OR NONCACHEABLE_RAM_SIZE STREQUAL ""))
    set(NONCACHEABLE_RAM_SIZE "32K" CACHE STRING "" FORCE)
endif()

find_package(hpm-sdk REQUIRED HINTS $ENV{HPM_SDK_BASE})

project(usb_i2c_bootloader)

if(HPM_SOC_SERIES STREQUAL "HPM6200")
    set(USB_I2C_TARGET_ID 2U)
else()
    set(USB_I2C_TARGET_ID 1U)
endif()

target_compile_definitions(app PRIVATE
    USB_I2C_BOOT_MODE=1U
    USB_I2C_FW_MAJOR=0U
    USB_I2C_FW_MINOR=1U
    USB_I2C_FW_PATCH=0U
    UBT_TARGET_CURRENT=${USB_I2C_TARGET_ID})

include(../usb_i2c/cmake/cherryusb_msos.cmake)

sdk_inc($ENV{HPM_SDK_BASE}/samples/cherryusb/config)
sdk_inc(../usb_i2c/src)
sdk_app_inc(src)
sdk_app_inc(../common)
sdk_app_inc(../boards/common)

sdk_app_src(src/main.c)
sdk_app_src(../usb_i2c/src/usb_desc.c)
sdk_app_src(../common/sha256.c)
sdk_app_src(../common/aes128.c)
sdk_app_src(../common/ed25519.c)
sdk_app_src(../common/boot_image.c)
sdk_app_src(../common/boot_proto.c)
sdk_app_src(../boards/common/boot_board.c)

generate_ide_projects()
