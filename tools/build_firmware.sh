#!/usr/bin/env bash
# Build HPM6360 or HPM6260 firmware into model-separated directories and output filenames.
# Usage: tools/build_firmware.sh <hpm6360|hpm6260> [app|slot|bootloader|all]
set -euo pipefail

usage() {
    echo "Usage: $0 <hpm6360|hpm6260> [app|slot|bootloader|all]"
}

if [[ $# -lt 1 || "$1" == "-h" || "$1" == "--help" ]]; then
    usage
    exit 0
fi

MCU="$1"
KIND="${2:-app}"

case "$MCU" in
    hpm6360)
        BOARD_ARG="hpm6300evk"
        ;;
    hpm6260)
        BOARD_ARG="hpm6260"
        ;;
    *)
        echo "unsupported MCU '${MCU}' (expected hpm6360 or hpm6260)" >&2
        usage >&2
        exit 1
        ;;
esac

case "$KIND" in
    app|slot|bootloader|all) ;;
    *)
        echo "unsupported build kind '${KIND}' (expected app, slot, bootloader, or all)" >&2
        usage >&2
        exit 1
        ;;
esac

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=tools/env.sh
source "${REPO_DIR}/tools/env.sh"

# Avoid host include/lib pollution during cross-compilation.
unset CPATH C_INCLUDE_PATH CPLUS_INCLUDE_PATH LIBRARY_PATH SDKROOT

BUILT_ELFS=()

build_one() {
    local src_dir="$1"
    local build_dir="$2"
    local artifact_name="$3"
    shift 3

    echo "==> Configuring ${MCU}: ${build_dir}"
    cmake -S "$src_dir" -B "$build_dir" -GNinja \
        "-DBOARD=${BOARD_ARG}" \
        -DCMAKE_BUILD_TYPE=release \
        "$@"
    echo "==> Building ${MCU}: ${artifact_name}"
    cmake --build "$build_dir"

    local out_dir="${build_dir}/output"
    local elf="${out_dir}/${artifact_name}.elf"
    local bin="${out_dir}/${artifact_name}.bin"
    [[ -f "$elf" && -f "$bin" ]] || {
        echo "expected outputs missing in ${out_dir} (${artifact_name}.{elf,bin})" >&2
        exit 1
    }
    BUILT_ELFS+=("$elf" "$bin")
}

if [[ "$KIND" == "app" || "$KIND" == "all" ]]; then
    build_one \
        "${REPO_DIR}/firmware/usb_i2c" \
        "${REPO_DIR}/firmware/usb_i2c/build-${MCU}" \
        "usb_i2c_${MCU}" \
        -DHPM_BUILD_TYPE=flash_xip
fi

if [[ "$KIND" == "slot" || "$KIND" == "all" ]]; then
    build_one \
        "${REPO_DIR}/firmware/usb_i2c" \
        "${REPO_DIR}/firmware/usb_i2c/build-${MCU}-slot" \
        "usb_i2c_${MCU}_slot" \
        -DUSB_I2C_BOOTLOADER_SLOT=ON
fi

if [[ "$KIND" == "bootloader" || "$KIND" == "all" ]]; then
    build_one \
        "${REPO_DIR}/firmware/bootloader" \
        "${REPO_DIR}/firmware/bootloader/build-${MCU}" \
        "usb_i2c_bootloader_${MCU}" \
        -DHPM_BUILD_TYPE=flash_xip
fi

echo ""
echo "Build complete (${MCU}, kind=${KIND}):"
for ((i = 0; i < ${#BUILT_ELFS[@]}; i += 2)); do
    elf="${BUILT_ELFS[i]}"
    bin="${BUILT_ELFS[i + 1]}"
    echo "  ELF: ${elf}"
    echo "  BIN: ${bin}"
    if [[ "$elf" != *"-slot/"* ]]; then
        echo "  Flash: tools/flash.sh --target ${MCU} ${elf}"
    fi
done
