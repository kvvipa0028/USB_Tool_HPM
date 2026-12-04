#!/usr/bin/env bash
# Flash an ELF to HPM6300EVK (HPM6360) or HPM6260 via OpenOCD.
# Usage: tools/flash.sh [--target hpm6360|hpm6260] [--probe ft2232|cmsis_dap|jlink] <firmware.elf>
set -euo pipefail

TARGET="hpm6360"
TARGET_EXPLICIT=0
if [[ -n "${HPM_TARGET:-}" ]]; then
    TARGET="${HPM_TARGET}"
    TARGET_EXPLICIT=1
fi
PROBE="${HPM_PROBE:-ft2232}"
ELF=""

while [[ $# -gt 0 ]]; do
    case "$1" in
        --target)
            TARGET="${2:?missing value for --target}"
            TARGET_EXPLICIT=1
            shift 2
            ;;
        --probe)
            PROBE="${2:?missing value for --probe}"
            shift 2
            ;;
        -h|--help)
            echo "Usage: $0 [--target hpm6360|hpm6260] [--probe ft2232|cmsis_dap|jlink] <firmware.elf>"
            exit 0
            ;;
        -*)
            echo "unknown option: $1" >&2
            exit 1
            ;;
        *)
            if [[ -n "$ELF" ]]; then
                echo "unexpected extra argument: $1" >&2
                exit 1
            fi
            ELF="$1"
            shift
            ;;
    esac
done

: "${ELF:?usage: $0 [--target hpm6360|hpm6260] [--probe ft2232|cmsis_dap|jlink] <firmware.elf>}"
[[ -f "$ELF" ]] || { echo "no such file: $ELF" >&2; exit 1; }
ELF="$(cd "$(dirname "$ELF")" && pwd)/$(basename "$ELF")"   # absolute: we cd below

ELF_LOWER="$(printf '%s' "$ELF" | tr '[:upper:]' '[:lower:]')"
ELF_MCU=""
if [[ "$ELF_LOWER" == *"hpm6260"* && "$ELF_LOWER" != *"hpm6360"* ]]; then
    ELF_MCU="hpm6260"
elif [[ "$ELF_LOWER" == *"hpm6360"* && "$ELF_LOWER" != *"hpm6260"* ]]; then
    ELF_MCU="hpm6360"
fi
if [[ -n "$ELF_MCU" ]]; then
    if [[ "$TARGET_EXPLICIT" -eq 1 && "$TARGET" != "$ELF_MCU" ]]; then
        echo "target mismatch: --target '${TARGET}' does not match firmware '${ELF}' (detected '${ELF_MCU}')" >&2
        exit 1
    fi
    if [[ "$TARGET_EXPLICIT" -eq 0 && "$TARGET" != "$ELF_MCU" ]]; then
        echo "Auto-selected --target ${ELF_MCU} from firmware path"
        TARGET="$ELF_MCU"
    fi
fi

: "${HPM_SDK_BASE:?HPM_SDK_BASE not set; run: source tools/env.sh}"

OPENOCD_DIR="${HPM_SDK_BASE}/boards/openocd"

case "$TARGET" in
    hpm6360)
        OPENOCD_BOARD="hpm6300evk"
        OPENOCD_SOC="hpm6360"
        OPENOCD_CFG="hpm6300_all_in_one.cfg"
        ;;
    hpm6260)
        OPENOCD_BOARD="hpm6200evk"
        OPENOCD_SOC="hpm6280-single-core"
        OPENOCD_CFG="hpm6280_all_in_one.cfg"
        ;;
    *)
        echo "unsupported --target '${TARGET}' (expected hpm6360 or hpm6260)" >&2
        exit 1
        ;;
esac

for f in \
    "${OPENOCD_DIR}/probes/${PROBE}.cfg" \
    "${OPENOCD_DIR}/soc/${OPENOCD_SOC}.cfg" \
    "${OPENOCD_DIR}/boards/${OPENOCD_BOARD}.cfg" \
    "${OPENOCD_DIR}/${OPENOCD_CFG}"; do
    [[ -f "$f" ]] || { echo "missing openocd cfg: $f" >&2; exit 1; }
done

cd "${OPENOCD_DIR}"
exec openocd \
    -c "set HPM_SDK_BASE ${HPM_SDK_BASE}; set BOARD ${OPENOCD_BOARD}; set PROBE ${PROBE};" \
    -f "${OPENOCD_CFG}" \
    -c "program ${ELF} verify reset exit"
