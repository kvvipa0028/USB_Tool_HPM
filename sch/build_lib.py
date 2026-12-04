#!/usr/bin/env python3
"""Generate project-local KiCad 10 symbol library (sch/lib/usb_bustool.kicad_sym)
and project file (sch/usb_bustool_evt.kicad_pro).

All pin numbers and names are cross-checked against official manufacturer datasheets:
- HPM6360IPA (eLQFP144L): HPMicro HPM6300 Datasheet Rev2.8 Sec 2.1 & 2.6 + EP VSS (145)
- SY6280AAC (SOT-23-5): Silergy SY6280 datasheet
- SY8089AAAC (SOT-23-5): Silergy SY8089 datasheet
- TPS61023DRL (SOT-563): TI SLVSF14B Sec 5
- TPS2553DBV (SOT-23-6): TI SLVS841G Sec 5
- PCA9617ADP (TSSOP-8): NXP PCA9617A Rev1.1 Sec 5
- TMUX1112RSV (UQFN-16 RSV): TI SCDS408C Sec 5 (Active-HIGH)
- TXU0204BQA (WQFN-14): TI SCES936A Sec 6
- SN74LXC1T45DCK (SC70-6): TI SCES934A Sec 5
- TCAN1044VDRB (VSON-8 DRB): TI SLLSF17D Sec 5
- PESD2CAN (SOT-23): Nexperia PESD2CAN datasheet
- PESD5V0S1BA (SOD-323): Nexperia PESD5V0S1BA datasheet
- SW_SP4T_Alps_SSSS212400 (THT 1P4T slide): Alps Alpine SSSS2 series catalog (update 2510)
"""

from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path

from kicad_tools.core.project_file import (
    apply_manufacturer_rules,
    create_minimal_project,
    save_project,
)
from kicad_tools.core.version import KICAD_GENERATOR_VERSION, KICAD_SYM_FORMAT_VERSION

GRID = 2.54  # mm (100 mil)


def g(n: int) -> float:
    """Return exact grid coordinate in mm."""
    return round(n * GRID, 4)


def q(s: str) -> str:
    """Escape and quote a string for KiCad S-expression."""
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


# Authoritative 144-pin eLQFP144L table extracted directly from HPM6300DSV28.pdf Sec 2.1 & 2.6
HPM6360_144_PINS: dict[int, str] = {
    1: "PA22", 2: "PA21", 3: "PA20", 4: "PA19", 5: "VDD_SOC", 6: "PA18", 7: "PA17", 8: "PA16",
    9: "PA15", 10: "PA14", 11: "PA13", 12: "VIO_01", 13: "PA12", 14: "PA11", 15: "PA10", 16: "PA09",
    17: "PA08", 18: "VDD_SOC", 19: "PA07", 20: "PA06", 21: "PA05", 22: "PA04", 23: "VIO_00", 24: "PA03",
    25: "PA02", 26: "PA01", 27: "PA00", 28: "VDD_SOC", 29: "DCDC_SNS", 30: "DCDC_GND", 31: "DCDC_LP",
    32: "DCDC_IN", 33: "PY07", 34: "PY06", 35: "PY05", 36: "PY04", 37: "PY03", 38: "PY02",
    39: "VDD_OTPCAP", 40: "PY01", 41: "VDD_PMCCAP", 42: "PY00", 43: "VPMC", 44: "RTC_XTALI",
    45: "RTC_XTALO", 46: "VBAT", 47: "PZ07", 48: "PZ06", 49: "PZ05", 50: "PZ04", 51: "PZ03",
    52: "PZ02", 53: "PZ01", 54: "PZ00", 55: "VDD_SOC", 56: "PC27", 57: "PC26", 58: "PC25",
    59: "PC24", 60: "PC23", 61: "VIO_02", 62: "PC22", 63: "PC21", 64: "PC20", 65: "PC19",
    66: "PC18", 67: "PC17", 68: "VDD_SOC", 69: "PC16", 70: "PC15", 71: "PC14", 72: "PC13",
    73: "PC12", 74: "PC11", 75: "PC10", 76: "PC09", 77: "VDD_SOC", 78: "PC08", 79: "PC07",
    80: "PC06", 81: "PC05", 82: "PC04", 83: "PC03", 84: "VREFL", 85: "VREFH", 86: "VIO_02",
    87: "VANA", 88: "XTALI", 89: "XTALO", 90: "VDD_SOC", 91: "USBVBUS", 92: "USB_DP", 93: "USB_DM",
    94: "VIO_01", 95: "PC02", 96: "PC01", 97: "PC00", 98: "PB31", 99: "PB30", 100: "PB29",
    101: "PB28", 102: "PB27", 103: "PB26", 104: "VDD_SOC", 105: "PB25", 106: "PB24", 107: "PB23",
    108: "PB22", 109: "PB21", 110: "PB20", 111: "PB19", 112: "PB18", 113: "VDD_SOC", 114: "PB17",
    115: "PB16", 116: "PB15", 117: "PB14", 118: "PB13", 119: "PB12", 120: "VIO_01", 121: "PB11",
    122: "PB10", 123: "PB09", 124: "PB08", 125: "PB07", 126: "VDD_SOC", 127: "PB06", 128: "PB05",
    129: "PB04", 130: "PB03", 131: "PB02", 132: "PB01", 133: "VIO_01", 134: "PB00", 135: "PA31",
    136: "PA30", 137: "PA29", 138: "PA28", 139: "PA27", 140: "VDD_SOC", 141: "PA26", 142: "PA25",
    143: "PA24", 144: "PA23",
}
HPM6360_ALL_PINS: dict[int, str] = {**HPM6360_144_PINS, 145: "VSS"}


@dataclass(frozen=True)
class PinSpec:
    number: str
    name: str
    etype: str  # input, output, bidirectional, tri_state, passive, power_in, power_out, open_collector, no_connect
    side: str   # left, right, top, bottom
    style: str = "line"


def _prop_block(
    key: str,
    val: str,
    x: float,
    y: float,
    hide: bool = False,
    justify: str | None = None,
) -> str:
    hide_str = "\n\t\t\t(hide yes)" if hide else ""
    just_str = f"\n\t\t\t\t(justify {justify})" if justify else ""
    return (
        f"\t\t(property {q(key)} {q(val)}\n"
        f"\t\t\t(at {x:.2f} {y:.2f} 0){hide_str}\n"
        f"\t\t\t(effects\n"
        f"\t\t\t\t(font\n"
        f"\t\t\t\t\t(size 1.27 1.27)\n"
        f"\t\t\t\t){just_str}\n"
        f"\t\t\t)\n"
        f"\t\t)"
    )


def _pin_sexp(pin: PinSpec, x: float, y: float, angle: int, length: float = 2.54) -> str:
    return (
        f"\t\t\t(pin {pin.etype} {pin.style}\n"
        f"\t\t\t\t(at {x:.2f} {y:.2f} {angle})\n"
        f"\t\t\t\t(length {length:.2f})\n"
        f"\t\t\t\t(name {q(pin.name)}\n"
        f"\t\t\t\t\t(effects (font (size 1.27 1.27)))\n"
        f"\t\t\t\t)\n"
        f"\t\t\t\t(number {q(pin.number)}\n"
        f"\t\t\t\t\t(effects (font (size 1.27 1.27)))\n"
        f"\t\t\t\t)\n"
        f"\t\t\t)"
    )


def build_grid_unit(
    sym_name: str,
    unit_idx: int,
    pins: list[PinSpec],
    half_w_grids: int,
    pin_len: float = 2.54,
) -> tuple[str, float, float]:
    """Place all pins on exact 2.54 mm grid multiples around (0, 0).

    Returns (unit_sexp_str, top_y, bot_y).
    """
    by_side = {s: [p for p in pins if p.side == s] for s in ("left", "right", "top", "bottom")}
    lr_max = max(len(by_side["left"]), len(by_side["right"]), 1)
    # Keep top_y and bot_y on exact 2.54 mm multiples
    # Left/right pins span y from +(lr_max//2)*2.54 downwards by steps of 2.54
    top_pin_idx = lr_max // 2
    bot_pin_idx = top_pin_idx - (lr_max - 1)
    # Box top/bottom add 1 grid padding if top/bottom pins exist, else 1 grid margin
    box_top_g = top_pin_idx + 1
    box_bot_g = bot_pin_idx - 1

    # Ensure box width fits top/bottom pins too
    tb_max = max(len(by_side["top"]), len(by_side["bottom"]), 0)
    min_half_w_tb = (tb_max // 2) + 1 if tb_max > 0 else 2
    hw_g = max(half_w_grids, min_half_w_tb)

    left_x = -g(hw_g)
    right_x = g(hw_g)
    top_y = g(box_top_g)
    bot_y = g(box_bot_g)

    lines = [
        f"\t\t(symbol {q(f'{sym_name}_{unit_idx}_1')}",
        "\t\t\t(rectangle",
        f"\t\t\t\t(start {left_x:.2f} {top_y:.2f})",
        f"\t\t\t\t(end {right_x:.2f} {bot_y:.2f})",
        "\t\t\t\t(stroke (width 0.254) (type default))",
        "\t\t\t\t(fill (type background))",
        "\t\t\t)",
    ]

    for i, p in enumerate(by_side["left"]):
        py = g(top_pin_idx - i)
        px = -g(hw_g + 1)
        lines.append(_pin_sexp(p, px, py, 0, pin_len))

    for i, p in enumerate(by_side["right"]):
        py = g(top_pin_idx - i)
        px = g(hw_g + 1)
        lines.append(_pin_sexp(p, px, py, 180, pin_len))

    for i, p in enumerate(by_side["top"]):
        start_g = -((len(by_side["top"]) - 1) // 2)
        px = g(start_g + i)
        py = g(box_top_g + 1)
        lines.append(_pin_sexp(p, px, py, 270, pin_len))

    for i, p in enumerate(by_side["bottom"]):
        start_g = -((len(by_side["bottom"]) - 1) // 2)
        px = g(start_g + i)
        py = g(box_bot_g - 1)
        lines.append(_pin_sexp(p, px, py, 90, pin_len))

    lines.append("\t\t)")
    return "\n".join(lines), top_y, bot_y


def build_symbol(
    name: str,
    ref: str,
    value: str,
    footprint: str,
    datasheet: str,
    description: str,
    units: list[tuple[list[PinSpec], int]],
    lcsc: str = "",
    mfr_part: str = "",
) -> str:
    """Build complete single-unit or multi-unit KiCad 10 symbol S-expression."""
    unit_blocks = [f"\t\t(symbol {q(f'{name}_0_1')}\n\t\t)"]
    max_top = 0.0
    min_bot = 0.0
    for idx, (pins, hw_g) in enumerate(units, start=1):
        ublock, ty, by = build_grid_unit(name, idx, pins, hw_g)
        unit_blocks.append(ublock)
        max_top = max(max_top, ty)
        min_bot = min(min_bot, by)

    props = [
        _prop_block("Reference", ref, 0.0, max_top + 3.81, hide=False),
        _prop_block("Value", value, 0.0, max_top + 1.27, hide=False),
        _prop_block("Footprint", footprint, 0.0, min_bot - 2.54, hide=True),
        _prop_block("Datasheet", datasheet, 0.0, min_bot - 5.08, hide=True),
        _prop_block("Description", description, 0.0, min_bot - 7.62, hide=True),
    ]
    if lcsc:
        props.append(_prop_block("LCSC", lcsc, 0.0, min_bot - 10.16, hide=True))
    if mfr_part:
        props.append(_prop_block("MFR_Part", mfr_part, 0.0, min_bot - 12.70, hide=True))

    header = [
        f"\t(symbol {q(name)}",
        "\t\t(pin_names (offset 1.016))",
        "\t\t(exclude_from_sim no)",
        "\t\t(in_bom yes)",
        "\t\t(on_board yes)",
        "\t\t(in_pos_files yes)",
        "\t\t(duplicate_pin_numbers_are_jumpers no)",
        *props,
        *unit_blocks,
        "\t\t(embedded_fonts no)",
        "\t)",
    ]
    return "\n".join(header)


def build_hpm6360_units() -> list[tuple[list[PinSpec], int]]:
    """Construct verified 3-unit symbol for HPM6360IPA (eLQFP-144 + EP 145)."""

    def p(num: int, label_suffix: str, etype: str, side: str) -> PinSpec:
        base = HPM6360_ALL_PINS[num]
        name = f"{base}/{label_suffix}" if label_suffix else base
        return PinSpec(str(num), name, etype, side)

    # Unit A: Power, DCDC, Clock, USB0, XPI0 Flash, BOOT, JTAG/UART0, RESET, Bootloader Button
    unit_a: list[PinSpec] = [
        # Top: Power Inputs
        p(32, "", "power_in", "top"),   # DCDC_IN
        p(43, "", "power_in", "top"),   # VPMC
        p(46, "", "power_in", "top"),   # VBAT
        p(23, "", "power_in", "top"),   # VIO_00
        p(12, "", "power_in", "top"),   # VIO_01
        p(94, "", "power_in", "top"),   # VIO_01
        p(120, "", "power_in", "top"),  # VIO_01
        p(133, "", "power_in", "top"),  # VIO_01
        p(61, "", "power_in", "top"),   # VIO_02
        p(86, "", "power_in", "top"),   # VIO_02
        p(87, "", "power_in", "top"),   # VANA
        p(85, "", "power_in", "top"),   # VREFH
        # Bottom: VSS, DCDC_GND, VREFL, VDD_SOC (11 pins), Cap pins
        p(145, "", "power_in", "bottom"),  # VSS (EP)
        p(30, "", "power_in", "bottom"),   # DCDC_GND
        p(84, "", "power_in", "bottom"),   # VREFL
        p(5, "", "power_in", "bottom"),    # VDD_SOC
        p(18, "", "power_in", "bottom"),   # VDD_SOC
        p(28, "", "power_in", "bottom"),   # VDD_SOC
        p(55, "", "power_in", "bottom"),   # VDD_SOC
        p(68, "", "power_in", "bottom"),   # VDD_SOC
        p(77, "", "power_in", "bottom"),   # VDD_SOC
        p(90, "", "power_in", "bottom"),   # VDD_SOC
        p(104, "", "power_in", "bottom"),  # VDD_SOC
        p(113, "", "power_in", "bottom"),  # VDD_SOC
        p(126, "", "power_in", "bottom"),  # VDD_SOC
        p(140, "", "power_in", "bottom"),  # VDD_SOC
        # Left: DCDC out/cap, Clock, Reset, Boot, Key, JTAG, UART0
        p(31, "", "power_out", "left"),    # DCDC_LP
        p(29, "", "power_in", "left"),     # DCDC_SNS
        p(41, "", "passive", "left"),      # VDD_PMCCAP
        p(39, "", "passive", "left"),      # VDD_OTPCAP
        p(88, "", "input", "left"),        # XTALI
        p(89, "", "output", "left"),       # XTALO
        p(44, "", "input", "left"),        # RTC_XTALI
        p(45, "", "output", "left"),       # RTC_XTALO
        p(53, "RESETN", "input", "left"),  # PZ01
        p(52, "BOOT_KEY", "input", "left"),# PZ02
        p(3, "BOOT0", "input", "left"),    # PA20
        p(2, "BOOT1", "input", "left"),    # PA21
        # Right: USB0, XPI0 NOR Flash (PA00-PA05), JTAG, UART0
        p(91, "", "input", "right"),            # USBVBUS (5V sense input via 10R)
        p(92, "", "bidirectional", "right"),    # USB_DP
        p(93, "", "bidirectional", "right"),    # USB_DM
        p(27, "XPI0_CS0", "output", "right"),   # PA00
        p(22, "XPI0_SCLK", "output", "right"),  # PA04
        p(24, "XPI0_D0", "bidirectional", "right"),  # PA03
        p(26, "XPI0_D1", "bidirectional", "right"),  # PA01
        p(25, "XPI0_D2", "bidirectional", "right"),  # PA02
        p(21, "XPI0_D3", "bidirectional", "right"),  # PA05
        p(42, "JTAG_TDO", "output", "right"),   # PY00
        p(40, "JTAG_TDI", "input", "right"),    # PY01
        p(38, "JTAG_TCK", "input", "right"),    # PY02
        p(37, "JTAG_TMS", "bidirectional", "right"), # PY03
        p(36, "JTAG_TRST", "input", "right"),   # PY04
        p(35, "PWDG_RST", "output", "right"),   # PY05
        p(34, "UART0_TXD", "output", "right"),  # PY06
        p(33, "UART0_RXD", "input", "right"),   # PY07
    ]

    # Unit B: Peripheral Buses, Control, ADC, Status LEDs
    unit_b: list[PinSpec] = [
        # Left: I2C0 + Ctrl, SPI3, UART1, PWM/CAP, CAN1, LIN(UART2), ADC, LEDs
        p(72, "I2C0_SCL", "bidirectional", "left"),  # PC13
        p(71, "I2C0_SDA", "bidirectional", "left"),  # PC14
        p(130, "I2C_PU_4K7", "output", "left"),      # PB03
        p(129, "I2C_PU_2K2", "output", "left"),      # PB04
        p(128, "I2C_EN", "output", "left"),          # PB05
        p(127, "VREF_FAULT_N", "input", "left"),     # PB06
        p(125, "DIG_OE", "output", "left"),          # PB07
        p(66, "SPI3_CS0", "output", "left"),         # PC18
        p(64, "SPI3_SCLK", "output", "left"),        # PC20
        p(63, "SPI3_MOSI", "output", "left"),        # PC21
        p(65, "SPI3_MISO", "input", "left"),         # PC19
        p(59, "UART1_TXD", "output", "left"),        # PC24
        p(58, "UART1_RXD", "input", "left"),         # PC25
        p(76, "GPTMR2_PWM", "output", "left"),       # PC09
        p(80, "GPTMR2_CAP", "input", "left"),        # PC06
        p(50, "CAN1_TXD", "output", "left"),         # PZ04
        p(49, "CAN1_RXD", "input", "left"),          # PZ05
        p(112, "CAN1_STB", "output", "left"),        # PB18
        p(103, "UART2_TXD", "output", "left"),       # PB26 (LIN DNP)
        p(102, "UART2_RXD", "input", "left"),        # PB27 (LIN DNP)
        p(69, "ADC_VREF", "input", "left"),          # PC16
        p(67, "ADC_VUSB", "input", "left"),          # PC17
        # Right: 8x GPIO + 8x DIR + 3x LED
        p(19, "GPIO_D0", "bidirectional", "right"),  # PA07
        p(143, "GPIO_D1", "bidirectional", "right"), # PA24
        p(78, "GPIO_D2", "bidirectional", "right"),  # PC08
        p(75, "GPIO_D3", "bidirectional", "right"),  # PC10
        p(74, "GPIO_D4", "bidirectional", "right"),  # PC11
        p(73, "GPIO_D5", "bidirectional", "right"),  # PC12
        p(57, "GPIO_D6", "bidirectional", "right"),  # PC26
        p(56, "GPIO_D7", "bidirectional", "right"),  # PC27
        p(124, "GPIO_DIR0", "output", "right"),      # PB08
        p(123, "GPIO_DIR1", "output", "right"),      # PB09
        p(122, "GPIO_DIR2", "output", "right"),      # PB10
        p(121, "GPIO_DIR3", "output", "right"),      # PB11
        p(119, "GPIO_DIR4", "output", "right"),      # PB12
        p(118, "GPIO_DIR5", "output", "right"),      # PB13
        p(117, "GPIO_DIR6", "output", "right"),      # PB14
        p(116, "GPIO_DIR7", "output", "right"),      # PB15
        p(8, "LED_SYS", "output", "right"),          # PA16
        p(7, "LED_BUS", "output", "right"),          # PA17
        p(6, "LED_ERR", "output", "right"),          # PA18
    ]

    used_nums = {int(ps.number) for ps in unit_a + unit_b}
    remaining = sorted(set(HPM6360_ALL_PINS.keys()) - used_nums)
    half = (len(remaining) + 1) // 2
    unit_c: list[PinSpec] = []
    for idx, num in enumerate(remaining):
        side = "left" if idx < half else "right"
        unit_c.append(PinSpec(str(num), HPM6360_ALL_PINS[num], "bidirectional", side))

    # Strict verification: 1..145 covered cleanly with zero duplicates or missing pins
    all_assigned = [int(ps.number) for ps in unit_a + unit_b + unit_c]
    assert len(all_assigned) == 145, f"Expected 145 pins, got {len(all_assigned)}"
    assert set(all_assigned) == set(range(1, 146)), "Missing or extra pin numbers in HPM6360IPA"
    for ps in unit_a + unit_b + unit_c:
        n = int(ps.number)
        expected_base = HPM6360_ALL_PINS[n]
        assert ps.name.split("/")[0] == expected_base, f"Pin {n}: {ps.name} != {expected_base}"

    return [
        (unit_a, 12),  # 60.96 mm wide box (plenty of room for pin names & top/bottom power pins)
        (unit_b, 12),  # 60.96 mm wide box (prevents left/right pin text touching center title)
        (unit_c, 6),   # 30.48 mm wide box for unused GPIOs
    ]


def generate_library(lib_path: Path) -> None:
    symbols: list[str] = []

    # 1. HPM6360IPA (3-unit MCU)
    symbols.append(
        build_symbol(
            name="HPM6360IPA",
            ref="U",
            value="HPM6360IPA",
            footprint="usb_bustool:LQFP-144-1EP_20x20mm_P0.5mm_EP5x5mm_ThermalVias_HPM6360",
            datasheet="https://www.hpmicro.com/Public/Uploads/uploadfile/files/20251124/HPM6300DSV28-779.pdf",
            description="HPMicro RISC-V MCU 648MHz, USB2.0 HS, CAN FD, 144-eLQFP",
            units=build_hpm6360_units(),
            lcsc="C9900033798",
            mfr_part="HPM6360IPA",
        )
    )

    # 2. SY6280AAC (SOT-23-5): 1=OUT, 2=GND, 3=ISET, 4=EN, 5=IN
    symbols.append(
        build_symbol(
            name="SY6280AAC",
            ref="U",
            value="SY6280AAC",
            footprint="Package_TO_SOT_SMD:SOT-23-5",
            datasheet="https://www.lcsc.com/datasheet/lcsc_datasheet_1810121532_Silergy-Corp-SY6280AAC_C55136.pdf",
            description="2.4-5.5V Programmable Current-Limit Load Switch w/ True RCB, SOT-23-5",
            units=[
                (
                    [
                        PinSpec("5", "IN", "power_in", "left"),
                        PinSpec("4", "EN", "input", "left"),
                        PinSpec("3", "ISET", "passive", "left"),
                        PinSpec("1", "OUT", "power_out", "right"),
                        PinSpec("2", "GND", "power_in", "bottom"),
                    ],
                    3,
                )
            ],
            lcsc="C55136",
            mfr_part="SY6280AAC",
        )
    )

    # 3. SY8089AAAC (SOT-23-5): 1=EN, 2=GND, 3=LX, 4=IN, 5=FB
    symbols.append(
        build_symbol(
            name="SY8089AAAC",
            ref="U",
            value="SY8089AAAC",
            footprint="Package_TO_SOT_SMD:SOT-23-5",
            datasheet="https://www.lcsc.com/datasheet/lcsc_datasheet_2108261630_Silergy-Corp-SY8089AAAC_C78988.pdf",
            description="2.7-5.5V 2A 1MHz Synchronous Step-Down Buck Converter, SOT-23-5",
            units=[
                (
                    [
                        PinSpec("4", "IN", "power_in", "left"),
                        PinSpec("1", "EN", "input", "left"),
                        PinSpec("3", "LX", "power_out", "right"),
                        PinSpec("5", "FB", "input", "right"),
                        PinSpec("2", "GND", "power_in", "bottom"),
                    ],
                    3,
                )
            ],
            lcsc="C78988",
            mfr_part="SY8089AAAC",
        )
    )

    # 4. TPS61023DRL (SOT-563): 1=FB, 2=EN, 3=VIN, 4=GND, 5=SW, 6=VOUT (TI SLVSF14B)
    symbols.append(
        build_symbol(
            name="TPS61023DRL",
            ref="U",
            value="TPS61023DRL",
            footprint="Package_TO_SOT_SMD:SOT-563",
            datasheet="https://www.ti.com/lit/ds/symlink/tps61023.pdf",
            description="3.7A Synchronous Boost Converter w/ True Disconnect, SOT-563",
            units=[
                (
                    [
                        PinSpec("3", "VIN", "power_in", "left"),
                        PinSpec("2", "EN", "input", "left"),
                        PinSpec("5", "SW", "passive", "right"),
                        PinSpec("6", "VOUT", "power_out", "right"),
                        PinSpec("1", "FB", "input", "right"),
                        PinSpec("4", "GND", "power_in", "bottom"),
                    ],
                    3,
                )
            ],
            mfr_part="TPS61023DRLR",
        )
    )

    # 5. TPS2553DBV (SOT-23-6): 1=IN, 2=GND, 3=EN(ActiveH), 4=~FAULT, 5=ILIM, 6=OUT (TI SLVS841G)
    symbols.append(
        build_symbol(
            name="TPS2553DBV",
            ref="U",
            value="TPS2553DBV",
            footprint="Package_TO_SOT_SMD:SOT-23-6",
            datasheet="https://www.ti.com/lit/ds/symlink/tps2553.pdf",
            description="Precision Current-Limited Power Switch w/ Reverse Blocking, SOT-23-6",
            units=[
                (
                    [
                        PinSpec("1", "IN", "power_in", "left"),
                        PinSpec("3", "EN", "input", "left"),
                        PinSpec("5", "ILIM", "passive", "left"),
                        PinSpec("6", "OUT", "power_out", "right"),
                        PinSpec("4", "~{FAULT}", "open_collector", "right"),
                        PinSpec("2", "GND", "power_in", "bottom"),
                    ],
                    4,
                )
            ],
            mfr_part="TPS2553DBVR",
        )
    )

    # 6. PCA9617ADP (TSSOP-8 / MSOP-8): 1=VCCA, 2=SCLA, 3=SDAA, 4=GND, 5=EN, 6=SDAB, 7=SCLB, 8=VCCB
    symbols.append(
        build_symbol(
            name="PCA9617ADP",
            ref="U",
            value="PCA9617ADP",
            footprint="Package_SO:MSOP-8_3x3mm_P0.65mm",
            datasheet="https://www.nxp.com/docs/en/data-sheet/PCA9617A.pdf",
            description="Level-Translating Fm+ I2C-bus Repeater (A:0.8-5.5V, B:2.2-5.5V), TSSOP-8",
            units=[
                (
                    [
                        PinSpec("1", "VCCA", "power_in", "top"),
                        PinSpec("8", "VCCB", "power_in", "top"),
                        PinSpec("2", "SCLA", "bidirectional", "left"),
                        PinSpec("3", "SDAA", "bidirectional", "left"),
                        PinSpec("7", "SCLB", "bidirectional", "right"),
                        PinSpec("6", "SDAB", "bidirectional", "right"),
                        PinSpec("5", "EN", "input", "right"),
                        PinSpec("4", "GND", "power_in", "bottom"),
                    ],
                    5,
                )
            ],
            mfr_part="PCA9617ADP,118",
        )
    )

    # 7. TMUX1112RSV (UQFN-16 RSV, Active HIGH): TI SCDS408C Table 5-1
    symbols.append(
        build_symbol(
            name="TMUX1112RSV",
            ref="U",
            value="TMUX1112RSV",
            footprint="Package_DFN_QFN:UQFN-16_1.8x2.6mm_P0.4mm",
            datasheet="https://www.ti.com/lit/ds/symlink/tmux1112.pdf",
            description="5V Low-Leakage 4-Ch 1:1 SPST Switch (Active-HIGH NO), UQFN-16 RSV",
            units=[
                (
                    [
                        PinSpec("11", "VDD", "power_in", "top"),
                        PinSpec("15", "SEL1", "input", "left"),
                        PinSpec("14", "SEL2", "input", "left"),
                        PinSpec("7", "SEL3", "input", "left"),
                        PinSpec("6", "SEL4", "input", "left"),
                        PinSpec("1", "S1", "passive", "left"),
                        PinSpec("12", "S2", "passive", "left"),
                        PinSpec("9", "S3", "passive", "left"),
                        PinSpec("4", "S4", "passive", "left"),
                        PinSpec("16", "D1", "passive", "right"),
                        PinSpec("13", "D2", "passive", "right"),
                        PinSpec("8", "D3", "passive", "right"),
                        PinSpec("5", "D4", "passive", "right"),
                        PinSpec("2", "NC", "no_connect", "right"),
                        PinSpec("10", "NC", "no_connect", "right"),
                        PinSpec("3", "GND", "power_in", "bottom"),
                    ],
                    4,
                )
            ],
            mfr_part="TMUX1112RSVR",
        )
    )

    # 8. TXU0204BQA (WQFN-14): TI SCES936A Table 6-1
    symbols.append(
        build_symbol(
            name="TXU0204BQA",
            ref="U",
            value="TXU0204BQA",
            footprint="Package_DFN_QFN:DHWQFN-14-1EP_2.5x3mm_P0.5mm_EP1x1.5mm",
            datasheet="https://www.ti.com/lit/ds/symlink/txu0204.pdf",
            description="4-Bit Fixed-Direction 2-Out/2-In Level Translator 1.1-5.5V, WQFN-14",
            units=[
                (
                    [
                        PinSpec("1", "VCCA", "power_in", "top"),
                        PinSpec("14", "VCCB", "power_in", "top"),
                        PinSpec("8", "OE", "input", "left"),
                        PinSpec("2", "A1", "input", "left"),
                        PinSpec("3", "A2", "input", "left"),
                        PinSpec("4", "A3Y", "tri_state", "left"),
                        PinSpec("5", "A4Y", "tri_state", "left"),
                        PinSpec("13", "B1Y", "tri_state", "right"),
                        PinSpec("12", "B2Y", "tri_state", "right"),
                        PinSpec("11", "B3", "input", "right"),
                        PinSpec("10", "B4", "input", "right"),
                        PinSpec("6", "NC", "no_connect", "right"),
                        PinSpec("9", "NC", "no_connect", "right"),
                        PinSpec("7", "GND", "power_in", "bottom"),
                        PinSpec("15", "EP", "power_in", "bottom"),
                    ],
                    4,
                )
            ],
            mfr_part="TXU0204BQAR",
        )
    )

    # 9. SN74LXC1T45DCK (SC70-6): TI SCES934A Table 5-1
    symbols.append(
        build_symbol(
            name="SN74LXC1T45DCK",
            ref="U",
            value="SN74LXC1T45DCK",
            footprint="Package_TO_SOT_SMD:SOT-363_SC-70-6",
            datasheet="https://www.ti.com/lit/ds/symlink/sn74lxc1t45.pdf",
            description="Single-Bit Dual-Supply Bus Transceiver 1.1-5.5V, SC70-6",
            units=[
                (
                    [
                        PinSpec("1", "VCCA", "power_in", "top"),
                        PinSpec("6", "VCCB", "power_in", "top"),
                        PinSpec("5", "DIR", "input", "left"),
                        PinSpec("3", "A", "bidirectional", "left"),
                        PinSpec("4", "B", "bidirectional", "right"),
                        PinSpec("2", "GND", "power_in", "bottom"),
                    ],
                    4,
                )
            ],
            mfr_part="SN74LXC1T45DCKR",
        )
    )

    # 10. TCAN1044VDRB (VSON-8 DRB): TI SLLSF17D Table 5-1
    symbols.append(
        build_symbol(
            name="TCAN1044VDRB",
            ref="U",
            value="TCAN1044VDRBRQ1",
            footprint="Package_DFN_QFN:Texas_DRB0008A",
            datasheet="https://www.ti.com/lit/ds/symlink/tcan1044v-q1.pdf",
            description="5Mbps CAN FD Transceiver w/ VIO Level Shifter (pin-compat TJA1042TK/3), VSON-8",
            units=[
                (
                    [
                        PinSpec("3", "VCC", "power_in", "top"),
                        PinSpec("5", "VIO", "power_in", "top"),
                        PinSpec("1", "TXD", "input", "left"),
                        PinSpec("4", "RXD", "tri_state", "left"),
                        PinSpec("8", "STB", "input", "left"),
                        PinSpec("7", "CANH", "bidirectional", "right"),
                        PinSpec("6", "CANL", "bidirectional", "right"),
                        PinSpec("2", "GND", "power_in", "bottom"),
                        PinSpec("9", "EP", "power_in", "bottom"),
                    ],
                    5,
                )
            ],
            mfr_part="TCAN1044VDRBRQ1",
        )
    )

    # 11. PESD2CAN (SOT-23): 1=K1, 2=K2, 3=GND
    symbols.append(
        build_symbol(
            name="PESD2CAN",
            ref="D",
            value="PESD2CAN",
            footprint="Package_TO_SOT_SMD:SOT-23",
            datasheet="https://www.lcsc.com/datasheet/lcsc_datasheet_1811151539_Nexperia-PESD2CAN-215_C75176.pdf",
            description="24V Dual Bidirectional CAN Bus ESD/Surge Protection, SOT-23",
            units=[
                (
                    [
                        PinSpec("1", "K1", "passive", "left"),
                        PinSpec("2", "K2", "passive", "left"),
                        PinSpec("3", "GND", "passive", "bottom"),
                    ],
                    3,
                )
            ],
            lcsc="C75176",
            mfr_part="PESD2CAN,215",
        )
    )

    # 12. PESD5V0S1BA (SOD-323): 1=K, 2=A
    symbols.append(
        build_symbol(
            name="PESD5V0S1BA",
            ref="D",
            value="PESD5V0S1BA",
            footprint="Diode_SMD:D_SOD-323",
            datasheet="https://assets.nexperia.com/documents/data-sheet/PESD5V0S1BA.pdf",
            description="5V Bidirectional ESD Protection Diode, SOD-323",
            units=[
                (
                    [
                        PinSpec("1", "K", "passive", "left"),
                        PinSpec("2", "A", "passive", "right"),
                    ],
                    2,
                )
            ],
            mfr_part="PESD5V0S1BA,115",
        )
    )

    # SW1 VREF selector: Alps Alpine SSSS212400, 1-pole 4-position horizontal slide, non-shorting,
    # 0.3 A 6 V DC (SSSS2 catalog, update 2510). Terminals come in pairs (1/6, 2/7, 3/8, 4/9, 5/10);
    # 3/8 is the common. The project footprint gives each pair one pad number, so this symbol uses
    # 1..5 = the front-row terminal numbers. Position a->1, b->2, c->4, d->5 is read from the catalog
    # circuit drawing (no truth table printed) -- confirm on a sample.
    symbols.append(
        build_symbol(
            name="SW_SP4T_Alps_SSSS212400",
            ref="SW",
            value="SSSS212400",
            footprint="usb_bustool:SW_Slide_SP4T_Alps_SSSS212400",
            datasheet="https://tech.alpsalpine.com/cms.media/product_catalog_sw_02_ssss2_en_5f16103499.pdf",
            description="Alps SSSS212400 1P4T horizontal slide switch, non-shorting, 0.3A 6V DC, THT",
            units=[
                (
                    [
                        PinSpec("3", "COM", "passive", "left"),
                        PinSpec("1", "A", "passive", "right"),
                        PinSpec("2", "B", "passive", "right"),
                        PinSpec("4", "C", "passive", "right"),
                        PinSpec("5", "D", "passive", "right"),
                    ],
                    4,
                )
            ],
            lcsc="C160872",
            mfr_part="SSSS212400",
        )
    )

    lib_text = (
        f"(kicad_symbol_lib\n"
        f"\t(version {KICAD_SYM_FORMAT_VERSION})\n"
        f"\t(generator \"kicad_symbol_editor\")\n"
        f"\t(generator_version {q(KICAD_GENERATOR_VERSION)})\n"
        + "\n".join(symbols)
        + "\n)\n"
    )
    lib_path.parent.mkdir(parents=True, exist_ok=True)
    lib_path.write_text(lib_text, encoding="utf-8")


def generate_project(pro_path: Path) -> None:
    proj = create_minimal_project(pro_path.name, clearance_mm=0.127)
    # JLCPCB 4-layer standard manufacturing rules (mm)
    proj = apply_manufacturer_rules(
        proj,
        min_clearance_mm=0.127,
        min_track_width_mm=0.127,
        min_via_diameter_mm=0.45,
        min_via_drill_mm=0.25,
        min_annular_ring_mm=0.10,
    )
    save_project(proj, pro_path)


def main() -> None:
    sch_dir = Path(__file__).resolve().parent
    generate_library(sch_dir / "lib" / "usb_bustool.kicad_sym")
    generate_project(sch_dir / "usb_bustool_evt.kicad_pro")
    print("Generated usb_bustool.kicad_sym and usb_bustool_evt.kicad_pro successfully.")


if __name__ == "__main__":
    main()
