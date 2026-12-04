#!/usr/bin/env python3
"""Generate the complete 5-sheet KiCad 10 hierarchical schematic for USB Bustool EVT v1.2.

Sheets:
  Page 1 (usb_bustool_evt.kicad_sch)   : Top-level hierarchy, architecture notes & DNP matrix
  Page 2 (01_power_usb.kicad_sch)      : USB Type-C, 4-layer short protection, 3.3V/1.8V/5.0V, VREF mux, ADC
  Page 3 (02_mcu_core.kicad_sch)       : HPM6360IPA (U7A/B/C), W25Q128, 24MHz XTAL, DCDC, Debug, LEDs
  Page 4 (03_i2c_digital_fe.kicad_sch) : Block A (PCA9617A + TMUX1112RSV) & Block B (SPI3/UART1/PWM/8x GPIO)
  Page 5 (04_can_lin.kicad_sch)        : Block C (TCAN1044V compact CAN FD) & Block C-LIN (TJA1021T DNP)
"""

from __future__ import annotations

import warnings
from collections import defaultdict
from pathlib import Path

from build_lib import HPM6360_ALL_PINS, generate_library, generate_project
from kicad_tools.schematic.models.elements import Wire
from kicad_tools.schematic.models.schematic import Schematic
from kicad_tools.schematic.models.symbol import SymbolInstance
from kicad_tools.sexp import SExp, builders

SCH_DIR = Path(__file__).resolve().parent
LOCAL_LIB = SCH_DIR / "lib" / "usb_bustool.kicad_sym"
PROJECT_NAME = "usb_bustool_evt"
DATE_STR = "2026-11"
REV_STR = "EVT-1.2"
COMPANY_STR = "USB_BUSTOOL"

GRID = 2.54


def g(n: int) -> float:
    return round(n * GRID, 4)


def qkey(pt: tuple[float, float]) -> tuple[int, int]:
    """Quantize point to 0.01 mm integer tuple for exact geometric matching."""
    return (int(round(pt[0] * 100)), int(round(pt[1] * 100)))


def make_sch(
    title: str,
    page: str,
    comment1: str,
    parent_uuid: str | None = None,
    sheet_file: str | None = None,
    pwr_start: int = 101,
) -> Schematic:
    sch = Schematic(
        title=title,
        date=DATE_STR,
        revision=REV_STR,
        company=COMPANY_STR,
        comment1=comment1,
        comment2="HPM6360IPA | Compact 4L EVT | PCA9617A + TMUX1112 + CAN FD",
        paper="A3",
        project_name=PROJECT_NAME,
        parent_uuid=parent_uuid,
        page=page,
        sheet_file=sheet_file,
        local_symbol_libs=[LOCAL_LIB],
    )
    sch._pwr_counter = pwr_start
    return sch


def add_passive_v(
    sch: Schematic,
    lib_id: str,
    x_grid: int,
    y_grid_top_pin: int,
    ref: str,
    value: str,
    footprint: str,
    *,
    rotation: float = 0,
    dnp: bool = False,
    in_bom: bool = True,
) -> SymbolInstance:
    """Place vertical 2-pin component (7.62mm pin span, both pins on exact 2.54mm grid)."""
    cx = g(x_grid)
    cy = round(g(y_grid_top_pin) + 3.81, 2)
    return sch.add_symbol(
        lib_id,
        cx,
        cy,
        ref,
        value,
        footprint=footprint,
        rotation=rotation,
        snap=False,
        dnp=dnp,
        in_bom=in_bom,
    )


def add_passive_h(
    sch: Schematic,
    lib_id: str,
    x_grid_left_pin: int,
    y_grid: int,
    ref: str,
    value: str,
    footprint: str,
    *,
    rotation: float = 90,
    dnp: bool = False,
    in_bom: bool = True,
) -> SymbolInstance:
    """Place horizontal 2-pin component (7.62mm pin span, both pins on exact 2.54mm grid)."""
    cx = round(g(x_grid_left_pin) + 3.81, 2)
    cy = g(y_grid)
    return sch.add_symbol(
        lib_id,
        cx,
        cy,
        ref,
        value,
        footprint=footprint,
        rotation=rotation,
        snap=False,
        dnp=dnp,
        in_bom=in_bom,
    )


def wire(sch: Schematic, p1: tuple[float, float], p2: tuple[float, float]) -> None:
    if qkey(p1) == qkey(p2):
        return
    with warnings.catch_warnings():
        warnings.simplefilter("ignore", UserWarning)
        sch.add_wire((round(p1[0], 2), round(p1[1], 2)), (round(p2[0], 2), round(p2[1], 2)), snap=False)


def wire_ortho(
    sch: Schematic,
    p1: tuple[float, float],
    p2: tuple[float, float],
    horiz_first: bool = True,
) -> None:
    if qkey(p1) == qkey(p2):
        return
    x1, y1 = p1
    x2, y2 = p2
    if abs(x1 - x2) < 1e-3 or abs(y1 - y2) < 1e-3:
        wire(sch, p1, p2)
        return
    mid = (x2, y1) if horiz_first else (x1, y2)
    wire(sch, p1, mid)
    wire(sch, mid, p2)


def add_gnd(sch: Schematic, pt: tuple[float, float], drop_mm: float = 2.54) -> tuple[float, float]:
    gx, gy = round(pt[0], 2), round(pt[1] + drop_mm, 2)
    if drop_mm > 0:
        wire(sch, pt, (gx, gy))
    sch.add_power("power:GND", gx, gy, rotation=0, snap=False)
    return (gx, gy)


def add_rail(sch: Schematic, name: str, pt: tuple[float, float], rise_mm: float = 2.54) -> tuple[float, float]:
    rx, ry = round(pt[0], 2), round(pt[1] - rise_mm, 2)
    if rise_mm > 0:
        wire(sch, pt, (rx, ry))
    sch.add_pwr_symbol(name, rx, ry, rotation=0, snap=False)
    return (rx, ry)


def add_pwr_flag(sch: Schematic, pt: tuple[float, float], dx_mm: float = 0.0, dy_mm: float = 0.0) -> None:
    fx, fy = round(pt[0] + dx_mm, 2), round(pt[1] + dy_mm, 2)
    if abs(dx_mm) > 1e-3 or abs(dy_mm) > 1e-3:
        wire_ortho(sch, pt, (fx, fy), horiz_first=True)
    sch.add_power("power:PWR_FLAG", fx, fy, rotation=0, snap=False)


def tie_global_left(
    sch: Schematic,
    pin_pos: tuple[float, float],
    name: str,
    shape: str = "bidirectional",
    stub_mm: float = 5.08,
) -> tuple[float, float]:
    px, py = round(pin_pos[0], 2), round(pin_pos[1], 2)
    lx = round(px - stub_mm, 2)
    wire(sch, (px, py), (lx, py))
    sch.add_global_label(name, lx, py, shape=shape, rotation=180, snap=False)
    return (lx, py)


def tie_global_right(
    sch: Schematic,
    pin_pos: tuple[float, float],
    name: str,
    shape: str = "bidirectional",
    stub_mm: float = 5.08,
) -> tuple[float, float]:
    px, py = round(pin_pos[0], 2), round(pin_pos[1], 2)
    rx = round(px + stub_mm, 2)
    wire(sch, (px, py), (rx, py))
    sch.add_global_label(name, rx, py, shape=shape, rotation=0, snap=False)
    return (rx, py)


def tie_local_left(sch: Schematic, pin_pos: tuple[float, float], name: str, stub_mm: float = 5.08) -> tuple[float, float]:
    px, py = round(pin_pos[0], 2), round(pin_pos[1], 2)
    lx = round(px - stub_mm, 2)
    wire(sch, (px, py), (lx, py))
    sch.add_label(name, lx, py, rotation=0, snap=False)
    return (lx, py)


def tie_local_right(sch: Schematic, pin_pos: tuple[float, float], name: str, stub_mm: float = 5.08) -> tuple[float, float]:
    px, py = round(pin_pos[0], 2), round(pin_pos[1], 2)
    rx = round(px + stub_mm, 2)
    wire(sch, (px, py), (rx, py))
    sch.add_label(name, rx, py, rotation=0, snap=False)
    return (rx, py)


def add_cap_gnd(
    sch: Schematic,
    x_grid: int,
    y_grid_top: int,
    ref: str,
    value: str,
    net_pt: tuple[float, float],
    footprint: str = "Capacitor_SMD:C_0402_1005Metric",
    *,
    dnp: bool = False,
    drop_gnd: float = 2.54,
) -> SymbolInstance:
    """Place vertical decoupling capacitor wired from net_pt (top) to GND (bottom)."""
    c = add_passive_v(
        sch, "Device:C", x_grid, y_grid_top, ref, value, footprint, dnp=dnp, in_bom=not dnp
    )
    p1 = c.pin_position("1")
    p2 = c.pin_position("2")
    wire_ortho(sch, net_pt, p1, horiz_first=True)
    add_gnd(sch, p2, drop_gnd)
    return c


def finalize_wires_and_junctions(sch: Schematic) -> None:
    """Split wires at any intentional T-junction / mid-segment pin, and place KiCad junctions."""
    candidate_pts: set[tuple[int, int]] = set()
    for w in sch.wires:
        candidate_pts.add(qkey((w.x1, w.y1)))
        candidate_pts.add(qkey((w.x2, w.y2)))
    for sym in sch.symbols:
        for _, pos in sym.all_pin_positions().items():
            candidate_pts.add(qkey(pos))
    for pwr in sch.power_symbols:
        candidate_pts.add(qkey((pwr.x, pwr.y)))
    for lbl in sch.labels:
        candidate_pts.add(qkey((lbl.x, lbl.y)))
    for gl in sch.global_labels:
        candidate_pts.add(qkey((gl.x, gl.y)))

    unique_segs: list[tuple[tuple[int, int], tuple[int, int]]] = []
    seen_segs: set[tuple[tuple[int, int], tuple[int, int]]] = set()
    for w in sch.wires:
        a, b = qkey((w.x1, w.y1)), qkey((w.x2, w.y2))
        if a == b:
            continue
        edge = (min(a, b), max(a, b))
        if edge not in seen_segs:
            seen_segs.add(edge)
            unique_segs.append((a, b))

    split_segs: list[tuple[tuple[int, int], tuple[int, int]]] = []
    final_seen: set[tuple[tuple[int, int], tuple[int, int]]] = set()
    for a, b in unique_segs:
        ax, ay = a
        bx, by = b
        pts_on_seg = [a, b]
        if ay == by:
            lo, hi = min(ax, bx), max(ax, bx)
            for cx, cy in candidate_pts:
                if cy == ay and lo < cx < hi:
                    pts_on_seg.append((cx, cy))
            pts_on_seg = sorted(set(pts_on_seg), key=lambda p: p[0])
        elif ax == bx:
            lo, hi = min(ay, by), max(ay, by)
            for cx, cy in candidate_pts:
                if cx == ax and lo < cy < hi:
                    pts_on_seg.append((cx, cy))
            pts_on_seg = sorted(set(pts_on_seg), key=lambda p: p[1])

        for p, r in zip(pts_on_seg, pts_on_seg[1:]):
            if p != r:
                edge = (min(p, r), max(p, r))
                if edge not in final_seen:
                    final_seen.add(edge)
                    split_segs.append((p, r))

    sch.wires = [
        Wire(
            x1=round(p[0] / 100.0, 2),
            y1=round(p[1] / 100.0, 2),
            x2=round(r[0] / 100.0, 2),
            y2=round(r[1] / 100.0, 2),
            uuid_str=sch._mint_uuid("wire", f"{p[0]},{p[1]}->{r[0]},{r[1]}"),
        )
        for p, r in split_segs
    ]

    deg: dict[tuple[int, int], int] = defaultdict(int)
    for p, r in split_segs:
        deg[p] += 1
        deg[r] += 1

    existing_junc = {qkey((j.x, j.y)) for j in sch.junctions}
    for pt_k, count in sorted(deg.items()):
        if count >= 3 and pt_k not in existing_junc:
            sch.add_junction(round(pt_k[0] / 100.0, 2), round(pt_k[1] / 100.0, 2), snap=False)
            existing_junc.add(pt_k)


def assert_no_sheet_shorts(sch: Schematic, sheet_label: str) -> None:
    """Assert no two distinct global labels or distinct power nets are shorted on a sheet."""
    parent: dict[tuple[int, int], tuple[int, int]] = {}

    def find(x: tuple[int, int]) -> tuple[int, int]:
        parent.setdefault(x, x)
        while parent[x] != x:
            parent[x] = parent[parent[x]]
            x = parent[x]
        return x

    def union(a: tuple[int, int], b: tuple[int, int]) -> None:
        ra, rb = find(a), find(b)
        if ra != rb:
            parent[ra] = rb

    for w in sch.wires:
        union(qkey((w.x1, w.y1)), qkey((w.x2, w.y2)))

    groups: dict[tuple[int, int], list[str]] = defaultdict(list)
    for pwr in sch.power_symbols:
        k = qkey((pwr.x, pwr.y))
        if pwr.value != "PWR_FLAG":
            groups[find(k)].append(f"PWR:{pwr.value}")
    for gl in sch.global_labels:
        k = qkey((gl.x, gl.y))
        groups[find(k)].append(f"GL:{gl.text}")
    for lbl in sch.labels:
        k = qkey((lbl.x, lbl.y))
        groups[find(k)].append(f"LBL:{lbl.text}")

    conflicts = []
    for _, items in groups.items():
        gls = sorted({x for x in items if x.startswith("GL:")})
        pwrs = sorted({x for x in items if x.startswith("PWR:")})
        if len(gls) > 1 or len(pwrs) > 1 or (gls and pwrs):
            conflicts.append((gls, pwrs))
    assert not conflicts, f"{sheet_label} net short(s) detected: {conflicts}"


def box_node(x1: float, y1: float, x2: float, y2: float, style: str = "dash") -> SExp:
    return SExp.list(
        "rectangle",
        SExp.list("start", round(x1, 2), round(y1, 2)),
        SExp.list("end", round(x2, 2), round(y2, 2)),
        builders.stroke(0.254, style),
        SExp.list("fill", SExp.list("type", "none")),
        builders.uuid_node(f"box-{x1:.1f}-{y1:.1f}-{x2:.1f}-{y2:.1f}"),
    )


def inject_extras_and_write(
    sch: Schematic,
    path: Path,
    boxes: list[tuple[float, float, float, float]] = (),
    sheets: list[dict] = (),
    all_sheet_instances: list[tuple[str, str]] = (),
    label: str = "",
) -> None:
    finalize_wires_and_junctions(sch)
    assert_no_sheet_shorts(sch, label or path.name)
    node = sch.to_sexp_node()

    if all_sheet_instances:
        for i, ch in enumerate(list(node.children)):
            if ch.name == "sheet_instances":
                si = SExp.list("sheet_instances")
                for sp, pg in all_sheet_instances:
                    si.append(SExp.list("path", sp, SExp.list("page", SExp.quoted_atom(pg))))
                node.children[i] = si
                break

    insert_idx = next(
        (i for i, ch in enumerate(node.children) if ch.name in ("sheet_instances", "embedded_fonts")),
        len(node.children),
    )

    for bx in boxes:
        node.children.insert(insert_idx, box_node(*bx))
        insert_idx += 1

    for sh in sheets:
        snode = SExp.list(
            "sheet",
            SExp.list("at", sh["x"], sh["y"]),
            SExp.list("size", sh["w"], sh["h"]),
            SExp.list("exclude_from_sim", "no"),
            SExp.list("in_bom", "yes"),
            SExp.list("on_board", "yes"),
            SExp.list("dnp", "no"),
            SExp.list("fields_autoplaced", "yes"),
            builders.stroke(0.254, "solid"),
            SExp.list("fill", SExp.list("color", 248, 250, 252, 1.0)),
            builders.uuid_node(sh["uuid"]),
            builders.property_node("Sheetname", sh["name"], sh["x"], round(sh["y"] - 1.8, 2)),
            builders.property_node("Sheetfile", sh["file"], sh["x"], round(sh["y"] + sh["h"] + 2.2, 2)),
        )
        node.children.insert(insert_idx, snode)
        insert_idx += 1

    path.write_text(node.to_string(), encoding="utf-8")


# ==============================================================================
# PAGE 1: ROOT HIERARCHY & ARCHITECTURE OVERVIEW
# ==============================================================================
def build_root_sheet(child_sheets: list[dict]) -> tuple[Schematic, list[tuple[float, float, float, float]]]:
    sch = make_sch(
        title="USB_BUSTOOL EVT v1.2 — Top-Level Architecture & Hierarchy",
        page="1",
        comment1="Top-Level Hierarchical Schematic (4 Sub-Sheets, 5 Pages Total)",
        pwr_start=1,
    )
    boxes = [
        (17.78, 17.78, 401.32, 33.02),
        (17.78, 187.96, 198.12, 274.32),
        (205.74, 187.96, 401.32, 256.54),
    ]
    sch.text_notes.append((
        "USB_BUSTOOL EVT v1.2 (HPM6360IPA 648MHz Single-Firmware USB2.0 HS Multi-Bus & CAN FD Tool)\n"
        "Board Target: Compact 4-Layer Double-Sided SMT (~55 x 38 mm) | Digital Passives 0402 | Power Bulk 0603 | CAN Split 0805",
        22.86, 22.86,
    ))
    sch.text_notes.append(("Sub-Sheet Directory:", 22.86, 53.34))

    summaries = [
        ("USB Type-C (5.1k CC1/CC2) + TPD2E2U06\nL0: 500mA 0603 Fuse + PESD5V0S1BA\nL1: SY6280AAC (13.7k = 496mA, RCB)\nL2: SY8089AAAC (3.3V) -> Star Branches:\n    ME6211C18 (1.8V + PPTC)\n    TPS61023DRL (5.0V Boost w/ True Off)\nL3: TPS2553 x2 (210k=130mA) + SW1 4-Pos\nADC Sense: VREF_BUS & +5V_USB_PROT", 35.56, 85.09),
        ("U7 HPM6360IPA (eLQFP-144 + EP_VSS)\n  U7A: Power, DCDC (4.7uH->1.2V),\n       XPI0 Flash on PA00-PA05, 24MHz,\n       USB0 HS, BOOT0/1, JTAG, UART0,\n       PZ01 RESETN & PZ02 BOOT_KEY\n  U7B: I2C0, SPI3, UART1, PWM/CAP,\n       CAN1, LIN(UART2), 8xGPIO+8xDIR,\n       ADC0/2 Sense, 3x Status LED\n  U7C: 49x Unused GPIOs w/ NoConnect", 220.98, 85.09),
        ("Block A (Always Populated):\n  PCA9617ADP (B=3.3V, A=VREF_BUS)\n  TMUX1112RSV (Active-HIGH NO switch)\n    -> Switchable 4.7k / 2.2k pull-ups\n  PESD5V0S1UL x2 + J2 JST-GH 4P\nBlock B (DNP-Trimmable):\n  TXU0304BQA (SPI3) + TXU0204BQA (UART/PWM)\n  8x SN74LXC1T45DCK (8x ind. DIR0..7)\n  4x TPD4E05U06DQA + J3 2x12 1.27mm", 35.56, 146.05),
        ("Block C (Compact Non-Isolated CAN FD):\n  TCAN1044VDRBRQ1 (VCC=5.0V, VIO=3.3V,\n    STB pulled HIGH -> Standby at reset)\n  ACT45B-510-2P CMC\n  Switchable Split 120R (60.4Rx2 + 4.7nF)\n  PESD2CAN + J4 3.81mm 3-Pin Terminal\nBlock C-LIN (Marked DNP Placeholder):\n  TJA1021xT on UART2 (PB26/PB27) + J5", 220.98, 146.05),
    ]
    for txt, tx, ty in summaries:
        sch.text_notes.append((txt, tx, ty))

    sch.text_notes.append((
        "POWER TREE & PROTECTION SUMMARY:\n"
        "1) USB Input Clamp: 0603 500mA Fast Fuse + PESD5V0S1BA\n"
        "2) USB Limit & RCB: SY6280AAC (RSET=13.7k 1% -> ~496mA, 2us)\n"
        "3) Main 3.3V Buck: SY8089AAAC (2.2uH, 200k//22pF + 44.2k -> 3.315V)\n"
        "4) Clean 5.0V Boost: TPS61023DRL (1.0uH, 147k + 20.0k -> 4.97V)\n"
        "5) 1.8V LDO: ME6211C18M5G + 100mA 0603 PPTC Fuse\n"
        "6) VREF_BUS Limit: TPS2553DBV x2 (210k -> 130mA) + SW1\n"
        "   /FAULT open-drain OR'd -> PB06 (VREF_FAULT_N)",
        22.86, 223.52,
    ))
    sch.text_notes.append((
        "DATASHEET & DNP BUILD VARIANTS (EVT v1.2):\n"
        "- Full Build: Core + Block A + Block B + Block C.\n"
        "- I2C-Only Build: Core + Block A; set Block B & Block C DNP.\n"
        "- Block C-LIN (U22, J5, R404-407, C405-406, D14): Always DNP.\n"
        "- Y2 (32.768kHz) & C124 (10pF Boost FF): DNP optional pads.\n"
        "- Verified Pin Corrections vs v1.1:\n"
        "  * HPM6360IPA XPI0 Flash -> PA00-PA05 (no PX pins on LQFP144)\n"
        "  * I2C Pull-Up Switch -> TMUX1112RSV (Active-HIGH, safe w/ 10k PD)\n"
        "  * 8x GPIO Shifter -> SN74LXC1T45DCK x8 (8x ind. DIR0..7)",
        210.82, 220.98,
    ))
    return sch, boxes


# ==============================================================================
# PAGE 2: POWER TREE & USB TYPE-C
# ==============================================================================
def build_power_usb_sheet(parent_uuid: str) -> tuple[Schematic, list[tuple[float, float, float, float]]]:
    sch = make_sch(
        title="USB Type-C & 4-Layer Protected Power Tree",
        page="2",
        comment1="USB-C, SY6280, SY8089 3.3V, ME6211 1.8V, TPS61023 5V, TPS2553 x2, SW1",
        parent_uuid=parent_uuid,
        sheet_file="01_power_usb.kicad_sch",
        pwr_start=101,
    )
    boxes = [
        (17.78, 22.86, 121.92, 144.78),   # 1A: USB-C + ESD
        (127.00, 22.86, 228.60, 106.68),  # 1B: L0 Fuse/TVS + L1 SY6280
        (127.00, 109.22, 228.60, 144.78), # 1G: SW1 throw back-feed blocking (review N2)
        (233.68, 22.86, 401.32, 144.78),  # 1C: L2 SY8089 3.3V Buck + Star Filter
        (17.78, 152.40, 162.56, 274.32),  # 1D: L2 1.8V LDO + TPS61023 5.0V Boost
        (167.64, 152.40, 314.96, 274.32), # 1E: L3 TPS2553 x2 + SW1 4-Pos VREF
        (320.04, 152.40, 401.32, 256.54), # 1F: ADC Voltage Sense Dividers
    ]

    # ---- 1A: USB Type-C & TPD2E2U06 ESD ----
    sch.text_notes.append(("1A. USB Type-C 2.0 Input & High-Speed ESD", 20.32, 26.67))
    j1 = sch.add_symbol(
        "Connector:USB_C_Receptacle_USB2.0_16P",
        g(14), g(31), "J1", "USB_C_16P",
        footprint="Connector_USB:USB_C_Receptacle_HCTL_HC-TYPE-C-16P-01A",
        snap=False,
    )
    add_gnd(sch, j1.pin_position("A1"), 2.54)
    add_pwr_flag(sch, j1.pin_position("A1"), 2.54, 2.54)
    wire_ortho(sch, j1.pin_position("SH"), (j1.pin_position("A1")[0], j1.pin_position("A1")[1] + 2.54), horiz_first=False)
    sch.add_no_connect(*j1.pin_position("A8"))
    sch.add_no_connect(*j1.pin_position("B8"))

    # VBUS (y=g(25)) -> rail + C101/C102 (placed cleanly at x=29,32 BELOW VBUS, well right of CC resistors?
    # Note: D-/D+ exit J1 at y=g(30..33)! So keep C101/C102 ABOVE or at x=30,33 with D-/D+ routed at y>=30?
    #Wait: VBUS is y_g=25, D- is y_g=30,31, D+ is y_g=32,33! So if R101/R102 are at x=24,27 y_top=28->31, they overlap y_g=30..33!
    # SOLUTION: Route D-/D+ DOWN first at x=21,22 to y_g=43,45 BEFORE R101/R102 at x=25,28!
    vbus_pt = j1.pin_position("A4")
    vbus_end = (g(35), vbus_pt[1])
    wire(sch, vbus_pt, vbus_end)
    add_rail(sch, "+5V_USB", (g(24), vbus_pt[1]), 5.08)
    add_pwr_flag(sch, (g(27), vbus_pt[1]), 0, -5.08)
    r104 = add_passive_h(sch, "Device:R", 35, 25, "R104", "10R", "Resistor_SMD:R_0402_1005Metric")
    tie_global_right(sch, r104.pin_position("2"), "USB_VBUS_SENS", "output", 5.08)

    # VBUS caps at x=30, 33 starting at y_top=26 -> GND at y=30 (clear of D-/D+ which turn down at x=21,22!)
    add_cap_gnd(sch, 30, 26, "C101", "4.7uF 10V", (g(30), vbus_pt[1]), "Capacitor_SMD:C_0603_1608Metric")
    add_cap_gnd(sch, 33, 26, "C102", "100nF", (g(33), vbus_pt[1]))

    # CC1 / CC2 (y_g=27, 28) -> route right past x=22 to x=24, 27 -> R101/R102 at y_top=29 -> GND at 33 (clear of D-/D+ which drop down at x=21,22!)
    cc1, cc2 = j1.pin_position("A5"), j1.pin_position("B5")
    r101 = add_passive_v(sch, "Device:R", 24, 29, "R101", "5.1k 1%", "Resistor_SMD:R_0402_1005Metric")
    r102 = add_passive_v(sch, "Device:R", 27, 29, "R102", "5.1k 1%", "Resistor_SMD:R_0402_1005Metric")
    wire_ortho(sch, cc1, r101.pin_position("1"), horiz_first=True)
    wire_ortho(sch, cc2, r102.pin_position("1"), horiz_first=True)
    add_gnd(sch, r101.pin_position("2"), 2.54)
    add_gnd(sch, r102.pin_position("2"), 2.54)

    # USB D- / D+ -> drop straight down at x=21 & x=22 to y=44/46, then right to D1 (TPD2E2U06DRL) & globals
    d1 = sch.add_symbol(
        "Power_Protection:TPD2E2U06DRL",
        g(34), g(45), "D1", "TPD2E2U06DRL",
        footprint="Package_TO_SOT_SMD:SOT-553",
        snap=False,
    )
    sch.add_no_connect(*d1.pin_position("1"))
    sch.add_no_connect(*d1.pin_position("2"))
    add_gnd(sch, d1.pin_position("4"), 2.54)

    dm_a, dm_b = j1.pin_position("A7"), j1.pin_position("B7")
    dp_a, dp_b = j1.pin_position("A6"), j1.pin_position("B6")
    dm_tap = (g(29), d1.pin_position("3")[1])
    dp_tap = (g(27), d1.pin_position("5")[1])

    wire(sch, dm_a, (g(21), dm_a[1]))
    wire_ortho(sch, dm_b, (g(21), dm_a[1]), horiz_first=True)
    wire_ortho(sch, (g(21), dm_a[1]), dm_tap, horiz_first=False)
    wire(sch, dm_tap, d1.pin_position("3"))

    wire(sch, dp_a, (g(22), dp_a[1]))
    wire_ortho(sch, dp_b, (g(22), dp_a[1]), horiz_first=True)
    wire_ortho(sch, (g(22), dp_a[1]), dp_tap, horiz_first=False)
    wire(sch, dp_tap, d1.pin_position("5"))

    dm_out = (g(29), g(51))
    dp_out = (g(27), g(53))
    wire(sch, dm_tap, dm_out)
    wire(sch, dp_tap, dp_out)
    tie_global_right(sch, dm_out, "USB_DN", "bidirectional", 10.16)
    tie_global_right(sch, dp_out, "USB_DP", "bidirectional", 12.70)

    # ---- 1B: Layer 0 Fuse + TVS + Layer 1 SY6280AAC ----
    sch.text_notes.append(("1B. Layer 0 Fuse/TVS & Layer 1 USB Switch (496mA, RCB)", 129.54, 26.67))
    f1 = add_passive_h(sch, "Device:Fuse", 54, 23, "F1", "500mA Fast", "Fuse:Fuse_0603_1608Metric")
    add_rail(sch, "+5V_USB", f1.pin_position("1"), 5.08)

    u1 = sch.add_symbol(
        "usb_bustool:SY6280AAC", g(76), g(28), "U1", "SY6280AAC",
        footprint="Package_TO_SOT_SMD:SOT-23-5", snap=False,
    )
    vf_y = f1.pin_position("2")[1]
    wire(sch, f1.pin_position("2"), (g(72), vf_y))
    add_pwr_flag(sch, (g(58), vf_y), 0, -2.54)
    wire_ortho(sch, (g(72), vf_y), u1.pin_position("5"), horiz_first=False)

    # Vertical PESD5V0S1BA aligned cleanly to 2.54mm grid via add_passive_v!
    d2 = add_passive_v(sch, "usb_bustool:PESD5V0S1BA", 60, 26, "D2", "PESD5V0S1BA", "Diode_SMD:D_SOD-323", rotation=270)
    wire(sch, (g(60), vf_y), d2.pin_position("1"))
    add_gnd(sch, d2.pin_position("2"), 2.54)

    add_cap_gnd(sch, 64, 26, "C103", "1uF", (g(64), vf_y))
    r105 = add_passive_v(sch, "Device:R", 68, 25, "R105", "10k", "Resistor_SMD:R_0402_1005Metric")
    wire(sch, (g(68), vf_y), r105.pin_position("1"))
    wire_ortho(sch, r105.pin_position("2"), u1.pin_position("4"), horiz_first=True)

    r106 = add_passive_v(sch, "Device:R", 68, 34, "R106", "13.7k 1%", "Resistor_SMD:R_0402_1005Metric")
    wire_ortho(sch, u1.pin_position("3"), r106.pin_position("1"), horiz_first=True)
    add_gnd(sch, r106.pin_position("2"), 2.54)
    add_gnd(sch, u1.pin_position("2"), 2.54)

    u1_out = u1.pin_position("1")
    wire(sch, u1_out, (g(87), u1_out[1]))
    add_rail(sch, "+5V_USB_PROT", (g(82), u1_out[1]), 5.08)
    add_cap_gnd(sch, 83, 31, "C104", "4.7uF 10V", (g(83), u1_out[1]), "Capacitor_SMD:C_0603_1608Metric")
    add_cap_gnd(sch, 87, 31, "C105", "100nF", (g(87), u1_out[1]))

    # ---- 1C: Layer 2 SY8089AAAC 3.3V Main Buck + Star Filter Branches ----
    sch.text_notes.append(("1C. Layer 2 Main Buck 5V -> +3V3 (SY8089AAAC) & Star Filter", 236.22, 26.67))
    u2 = sch.add_symbol(
        "usb_bustool:SY8089AAAC", g(108), g(28), "U2", "SY8089AAAC",
        footprint="Package_TO_SOT_SMD:SOT-23-5", snap=False,
    )
    in2 = u2.pin_position("4")
    in2_bus = (g(96), in2[1])
    wire(sch, in2_bus, in2)
    add_rail(sch, "+5V_USB_PROT", in2_bus, 5.08)
    add_cap_gnd(sch, 97, 30, "C106", "10uF 10V", (g(97), in2[1]), "Capacitor_SMD:C_0603_1608Metric")
    add_cap_gnd(sch, 100, 30, "C107", "100nF", (g(100), in2[1]))
    r107 = add_passive_v(sch, "Device:R", 103, 21, "R107", "100k", "Resistor_SMD:R_0402_1005Metric")
    wire_ortho(sch, (g(100), in2[1]), r107.pin_position("1"), horiz_first=False)
    wire_ortho(sch, r107.pin_position("2"), u2.pin_position("1"), horiz_first=False)
    add_gnd(sch, u2.pin_position("2"), 2.54)

    lx2 = u2.pin_position("3")
    l1 = add_passive_h(sch, "Device:L", 116, 27, "L1", "2.2uH 3A", "Inductor_SMD:L_1008_2520Metric")
    wire_ortho(sch, lx2, l1.pin_position("1"), horiz_first=True)
    v33_y = l1.pin_position("2")[1]
    wire(sch, l1.pin_position("2"), (g(136), v33_y))
    add_rail(sch, "+3V3", (g(123), v33_y), 5.08)
    add_pwr_flag(sch, (g(127), v33_y), 0, -5.08)

    add_cap_gnd(sch, 130, 31, "C108", "22uF 10V", (g(130), v33_y), "Capacitor_SMD:C_0603_1608Metric")
    add_cap_gnd(sch, 133, 31, "C109", "22uF 10V", (g(133), v33_y), "Capacitor_SMD:C_0603_1608Metric")
    add_cap_gnd(sch, 136, 31, "C110", "100nF", (g(136), v33_y))

    r108 = add_passive_v(sch, "Device:R", 121, 31, "R108", "200k 1%", "Resistor_SMD:R_0402_1005Metric")
    c111 = add_passive_v(sch, "Device:C", 125, 31, "C111", "22pF", "Capacitor_SMD:C_0402_1005Metric")
    r109 = add_passive_v(sch, "Device:R", 121, 38, "R109", "44.2k 1%", "Resistor_SMD:R_0402_1005Metric")
    wire(sch, (g(121), v33_y), r108.pin_position("1"))
    wire_ortho(sch, (g(125), v33_y), c111.pin_position("1"), horiz_first=False)
    wire(sch, r108.pin_position("2"), r109.pin_position("1"))
    wire_ortho(sch, c111.pin_position("2"), (g(121), r108.pin_position("2")[1]), horiz_first=False)
    wire_ortho(sch, r108.pin_position("2"), u2.pin_position("5"), horiz_first=True)
    add_gnd(sch, r109.pin_position("2"), 2.54)

    fb1 = add_passive_h(sch, "Device:FerriteBead", 142, 21, "FB1", "600R@100M", "Inductor_SMD:L_0402_1005Metric")
    fb2 = add_passive_h(sch, "Device:FerriteBead", 142, 37, "FB2", "600R@100M", "Inductor_SMD:L_0603_1608Metric")
    add_rail(sch, "+3V3", (fb1.pin_position("1")[0] - 2.54, fb1.pin_position("1")[1]), 2.54)
    wire(sch, (fb1.pin_position("1")[0] - 2.54, fb1.pin_position("1")[1]), fb1.pin_position("1"))
    add_rail(sch, "+3V3", (fb2.pin_position("1")[0] - 2.54, fb2.pin_position("1")[1]), 2.54)
    wire(sch, (fb2.pin_position("1")[0] - 2.54, fb2.pin_position("1")[1]), fb2.pin_position("1"))

    ana_y = fb1.pin_position("2")[1]
    wire(sch, fb1.pin_position("2"), (g(154), ana_y))
    add_rail(sch, "+3V3_ANA", (g(149), ana_y), 5.08)
    add_pwr_flag(sch, (g(153), ana_y), 0, -5.08)
    add_cap_gnd(sch, 150, 24, "C112", "1uF", (g(150), ana_y))
    add_cap_gnd(sch, 154, 24, "C113", "100nF", (g(154), ana_y))

    bst_y = fb2.pin_position("2")[1]
    wire(sch, fb2.pin_position("2"), (g(154), bst_y))
    add_rail(sch, "+3V3_BST", (g(149), bst_y), 5.08)
    add_pwr_flag(sch, (g(153), bst_y), 0, -5.08)
    add_cap_gnd(sch, 150, 40, "C114", "10uF 10V", (g(150), bst_y), "Capacitor_SMD:C_0603_1608Metric")
    add_cap_gnd(sch, 154, 40, "C115", "100nF", (g(154), bst_y))

    # ---- 1D: 1.8V LDO (ME6211C18M5 + PPTC) & 5.0V Boost (TPS61023DRL) ----
    sch.text_notes.append(("1D. Layer 2: 1.8V LDO (+PPTC) & 5.0V Boost (TPS61023DRL)", 20.32, 156.21))
    u3 = sch.add_symbol(
        "Regulator_Linear:ME6211C18M5", g(18), g(70), "U3", "ME6211C18M5G",
        footprint="Package_TO_SOT_SMD:SOT-23-5", snap=False,
    )
    vin3 = u3.pin_position("1")
    wire(sch, (g(11), vin3[1]), vin3)
    add_rail(sch, "+3V3", (g(11), vin3[1]), 5.08)
    wire_ortho(sch, (g(13), vin3[1]), u3.pin_position("3"), horiz_first=False)
    add_cap_gnd(sch, 12, 73, "C116", "1uF", (g(12), vin3[1]))
    add_gnd(sch, u3.pin_position("2"), 2.54)

    vout3 = u3.pin_position("5")
    f2 = add_passive_h(sch, "Device:Polyfuse", 30, 69, "F2", "100mA PPTC", "Fuse:Fuse_0603_1608Metric")
    wire(sch, vout3, f2.pin_position("1"))
    add_cap_gnd(sch, 27, 73, "C117", "1uF", (g(27), vout3[1]))
    v18_y = f2.pin_position("2")[1]
    wire(sch, f2.pin_position("2"), (g(41), v18_y))
    add_rail(sch, "+1V8_REF", (g(37), v18_y), 5.08)
    add_pwr_flag(sch, (g(41), v18_y), 0, -5.08)
    add_cap_gnd(sch, 38, 73, "C118", "100nF", (g(38), v18_y))

    u4 = sch.add_symbol(
        "usb_bustool:TPS61023DRL", g(40), g(90), "U4", "TPS61023DRL",
        footprint="Package_TO_SOT_SMD:SOT-563", snap=False,
    )
    vin4 = u4.pin_position("3")
    wire(sch, (g(25), vin4[1]), vin4)
    add_rail(sch, "+3V3_BST", (g(25), vin4[1]), 5.08)
    add_cap_gnd(sch, 27, 94, "C119", "10uF 10V", (g(27), vin4[1]), "Capacitor_SMD:C_0603_1608Metric")
    add_cap_gnd(sch, 30, 94, "C120", "100nF", (g(30), vin4[1]))
    # R111 hangs below the VIN bus (pin 1 sits on it) and reaches EN from underneath; above the
    # bus, both the feed and the EN leg had to cross R111's own pins and shorted it out.
    r111 = add_passive_v(sch, "Device:R", 33, 89, "R111", "100k", "Resistor_SMD:R_0402_1005Metric")
    wire_ortho(sch, r111.pin_position("2"), u4.pin_position("2"), horiz_first=True)
    add_gnd(sch, u4.pin_position("4"), 2.54)

    l2 = add_passive_h(sch, "Device:L", 35, 81, "L2", "1.0uH >=3.5A", "Inductor_SMD:L_Cenker_CKCS3015")
    wire_ortho(sch, (g(25), vin4[1]), l2.pin_position("1"), horiz_first=False)
    wire_ortho(sch, l2.pin_position("2"), u4.pin_position("5"), horiz_first=True)

    vout4 = u4.pin_position("6")
    wire(sch, vout4, (g(59), vout4[1]))
    add_rail(sch, "+5V_CLEAN", (g(50), vout4[1]), 5.08)
    add_cap_gnd(sch, 53, 93, "C121", "22uF 10V", (g(53), vout4[1]), "Capacitor_SMD:C_0603_1608Metric")
    add_cap_gnd(sch, 56, 93, "C122", "22uF 10V", (g(56), vout4[1]), "Capacitor_SMD:C_0603_1608Metric")
    add_cap_gnd(sch, 59, 93, "C123", "100nF", (g(59), vout4[1]))

    r112 = add_passive_v(sch, "Device:R", 47, 94, "R112", "147k 1%", "Resistor_SMD:R_0402_1005Metric")
    c124 = add_passive_v(sch, "Device:C", 50, 94, "C124", "10pF DNP", "Capacitor_SMD:C_0402_1005Metric", dnp=True)
    r113 = add_passive_v(sch, "Device:R", 47, 100, "R113", "20.0k 1%", "Resistor_SMD:R_0402_1005Metric")
    wire(sch, (g(47), vout4[1]), r112.pin_position("1"))
    wire_ortho(sch, (g(50), vout4[1]), c124.pin_position("1"), horiz_first=False)
    wire(sch, r112.pin_position("2"), r113.pin_position("1"))
    wire_ortho(sch, c124.pin_position("2"), r112.pin_position("2"), horiz_first=False)
    wire_ortho(sch, r112.pin_position("2"), u4.pin_position("1"), horiz_first=True)
    add_gnd(sch, r113.pin_position("2"), 2.54)

    # ---- 1E: Layer 3 External VREF Current Limiters (TPS2553DBV x2) & SW1 ----
    sch.text_notes.append(("1E. Layer 3 VREF Current Limiters (TPS2553 130mA) & SW1", 170.18, 156.21))
    u5 = sch.add_symbol(
        "usb_bustool:TPS2553DBV", g(82), g(70), "U5", "TPS2553DBV",
        footprint="Package_TO_SOT_SMD:SOT-23-6", snap=False,
    )
    add_rail(sch, "+3V3", (u5.pin_position("1")[0] - 5.08, u5.pin_position("1")[1]), 5.08)
    wire(sch, (u5.pin_position("1")[0] - 5.08, u5.pin_position("1")[1]), u5.pin_position("1"))
    r114 = add_passive_h(sch, "Device:R", 71, 70, "R114", "10k", "Resistor_SMD:R_0402_1005Metric")
    wire(sch, r114.pin_position("2"), u5.pin_position("3"))
    add_rail(sch, "+3V3", r114.pin_position("1"), 5.08)
    r115 = add_passive_v(sch, "Device:R", 71, 74, "R115", "210k 1%", "Resistor_SMD:R_0402_1005Metric")
    wire_ortho(sch, u5.pin_position("5"), r115.pin_position("1"), horiz_first=True)
    add_gnd(sch, r115.pin_position("2"), 2.54)
    add_gnd(sch, u5.pin_position("2"), 2.54)
    u5_out = u5.pin_position("6")
    wire(sch, u5_out, (g(91), u5_out[1]))
    add_rail(sch, "+3V3_LIM", (g(91), u5_out[1]), 5.08)
    add_cap_gnd(sch, 90, 73, "C125", "1uF", (g(90), u5_out[1]))

    u6 = sch.add_symbol(
        "usb_bustool:TPS2553DBV", g(82), g(94), "U6", "TPS2553DBV",
        footprint="Package_TO_SOT_SMD:SOT-23-6", snap=False,
    )
    add_rail(sch, "+5V_CLEAN", (u6.pin_position("1")[0] - 5.08, u6.pin_position("1")[1]), 5.08)
    wire(sch, (u6.pin_position("1")[0] - 5.08, u6.pin_position("1")[1]), u6.pin_position("1"))
    r116 = add_passive_h(sch, "Device:R", 71, 94, "R116", "10k", "Resistor_SMD:R_0402_1005Metric")
    wire(sch, r116.pin_position("2"), u6.pin_position("3"))
    add_rail(sch, "+3V3", r116.pin_position("1"), 5.08)
    r117 = add_passive_v(sch, "Device:R", 71, 98, "R117", "210k 1%", "Resistor_SMD:R_0402_1005Metric")
    wire_ortho(sch, u6.pin_position("5"), r117.pin_position("1"), horiz_first=True)
    add_gnd(sch, r117.pin_position("2"), 2.54)
    add_gnd(sch, u6.pin_position("2"), 2.54)
    u6_out = u6.pin_position("6")
    wire(sch, u6_out, (g(91), u6_out[1]))
    add_rail(sch, "+5V_LIM", (g(91), u6_out[1]), 5.08)
    add_cap_gnd(sch, 90, 97, "C126", "1uF", (g(90), u6_out[1]))

    flt_bus = (g(95), u5.pin_position("4")[1])
    wire(sch, u5.pin_position("4"), flt_bus)
    wire_ortho(sch, u6.pin_position("4"), flt_bus, horiz_first=True)
    r118 = add_passive_v(sch, "Device:R", 95, 65, "R118", "10k", "Resistor_SMD:R_0402_1005Metric")
    add_rail(sch, "+3V3", r118.pin_position("1"), 2.54)
    wire(sch, r118.pin_position("2"), flt_bus)
    tie_global_right(sch, flt_bus, "VREF_FAULT_N", "output", 7.62)

    # SW1 = Alps SSSS212400 1P4T non-shorting slide (review M4, user-approved 2026-12-01); pins 1/2/4/5
    # are positions a/b/c/d, 3 is the common (see build_lib.py for the terminal-pair note).
    sw1 = sch.add_symbol(
        "usb_bustool:SW_SP4T_Alps_SSSS212400", g(108), g(83), "SW1", "SSSS212400",
        footprint="usb_bustool:SW_Slide_SP4T_Alps_SSSS212400", snap=False,
    )
    fan = [
        ("1", "SEL_EXT", 114, 76, False),  # position a: EXT via A2 + U25 (block 1G)
        ("2", "SEL_1V8", 119, 80, False),  # position b: +1V8_REF via U26
        ("4", "SEL_3V3", 114, 86, False),  # position c: +3V3_LIM via R123 + U27
        ("5", "+5V_LIM",  119, 90, False),       # position d
    ]
    for pnum, rname, tx_g, ty_g, need_flag in fan:
        p = sw1.pin_position(pnum)
        dest = (g(tx_g), g(ty_g))
        wire_ortho(sch, p, dest, horiz_first=True)
        tip = (dest[0] + 5.08, dest[1])
        wire(sch, dest, tip)
        add_rail(sch, rname, tip, 2.54)
        if need_flag:
            add_pwr_flag(sch, tip, 2.54, -2.54)

    vref_com = sw1.pin_position("3")
    vref_bus_pt = (g(100), vref_com[1])
    wire(sch, vref_com, vref_bus_pt)
    add_rail(sch, "VREF_BUS", vref_bus_pt, 5.08)
    add_pwr_flag(sch, (g(97), vref_com[1]), 0, -5.08)
    wire(sch, (g(97), vref_com[1]), vref_bus_pt)
    add_cap_gnd(sch, 98, 86, "C127", "10uF 10V", (g(98), vref_com[1]), "Capacitor_SMD:C_0603_1608Metric")
    add_cap_gnd(sch, 101, 86, "C128", "100nF", (g(101), vref_com[1]))
    # R125 bleeder (review N2): with back-feed blocked (block 1G), VREF_BUS would otherwise hold the old, higher
    # voltage for ~1 s after SW1 moves down a step; 10k x ~11 uF brings it down in ~50-130 ms.
    wire(sch, (g(96), vref_com[1]), (g(97), vref_com[1]))
    r125 = add_passive_v(sch, "Device:R", 96, 83, "R125", "10k", "Resistor_SMD:R_0402_1005Metric")
    wire(sch, (g(96), vref_com[1]), r125.pin_position("1"))
    add_gnd(sch, r125.pin_position("2"), 2.54)
    sch.text_notes.append((
        "SW1 position is NOT MCU-readable\n"
        "(review H2, decided 2026-12-01): firmware\n"
        "only measures VREF_BUS via PC16 (ADC_VREF)\n"
        "and must report FRONTEND source as unknown.",
        254.00, 241.30,
    ))

    # ---- 1G: SW1 throw back-feed blocking (review N2, user-approved 2026-12-01) ----
    # SW1 is break-before-make: when it moves from a higher source to a lower one, VREF_BUS (~11 uF) still holds
    # the old voltage. Without blocking, that charge dumps through U5 (TPS2553 needs 3-7 ms to see reverse) into
    # +3V3 (~3.60 V peak = HPM6360 VIO abs max), through ME6211's body diode, or through A2 into the target.
    # Each throw now has an LM66100 ideal diode with CE tied to VOUT (reverse-current blocking, tOFF ~2 us typ);
    # the 3.3 V throw also gets R123 0.47R so the dump into +3V3 stays small while U27 turns off, and the EXT
    # throw gets R124 4.7R so U25's reverse spike cannot charge C324 (which would then drain into the target).
    sch.text_notes.append(("1G. SW1 Throw Back-Feed Blocking (LM66100 x3, review N2)", 129.54, 113.03))

    def throw_block(x0: int, src: str, out: str, uref: str, series_r: tuple[str, str] | None = None, cin: str | None = None) -> None:
        y = 48
        add_rail(sch, src, (g(x0), g(y)), 2.54)
        lm = sch.add_symbol("Power_Management:LM66100DCK", g(x0 + 8), g(y + 1), uref, "LM66100DCKR",
                            footprint="Package_TO_SOT_SMD:SOT-363_SC-70-6", snap=False)
        vin = lm.pin_position("1")
        if series_r:
            r = add_passive_h(sch, "Device:R", x0 + 1, y, series_r[0], series_r[1], "Resistor_SMD:R_0603_1608Metric")
            wire(sch, (g(x0), g(y)), r.pin_position("1"))
            wire(sch, r.pin_position("2"), vin)
            add_pwr_flag(sch, r.pin_position("2"), 0, -2.54)
        else:
            wire(sch, (g(x0), g(y)), vin)
        if cin:
            add_cap_gnd(sch, x0 + 2, y + 1, cin, "1uF", (g(x0 + 2), g(y)))
        ce = lm.pin_position("3")
        wire(sch, ce, (g(x0 + 4), ce[1]))
        wire(sch, (g(x0 + 4), ce[1]), (g(x0 + 4), ce[1] + 2.54))
        sch.add_pwr_symbol(out, g(x0 + 4), ce[1] + 2.54, rotation=180, snap=False)  # CE = VOUT (RCB mode)
        add_gnd(sch, lm.pin_position("2"), 2.54)
        # ST (open-drain status) unused: left open with a no-connect. The datasheet suggests GND, but GND carries a
        # PWR_FLAG and KiCad ERC rejects open-collector-to-power-output; a floating unused open-drain pin is harmless.
        sch.add_no_connect(*lm.pin_position("5"))
        sch.add_no_connect(*lm.pin_position("4"))
        vout = lm.pin_position("6")
        wire(sch, vout, (g(x0 + 12), vout[1]))
        add_rail(sch, out, (g(x0 + 12), vout[1]), 2.54)

    throw_block(51, "VREF_EXT_PROT", "SEL_EXT", "U25", series_r=("R124", "4.7R 1%"))   # R124 keeps U25's reverse spike out of C324
    throw_block(64, "+1V8_REF", "SEL_1V8", "U26", cin="C131")
    throw_block(77, "+3V3_LIM", "SEL_3V3", "U27", series_r=("R123", "0.47R 1%"))

    # ---- 1F: ADC Voltage Sense Dividers ----
    sch.text_notes.append(("1F. ADC Voltage Sense (1/2 Div)", 322.58, 156.21))
    r119 = add_passive_v(sch, "Device:R", 132, 68, "R119", "100k 1%", "Resistor_SMD:R_0402_1005Metric")
    r120 = add_passive_v(sch, "Device:R", 132, 74, "R120", "100k 1%", "Resistor_SMD:R_0402_1005Metric")
    add_rail(sch, "VREF_BUS", r119.pin_position("1"), 5.08)
    mid_vref = r119.pin_position("2")
    wire(sch, mid_vref, r120.pin_position("1"))
    add_gnd(sch, r120.pin_position("2"), 2.54)
    add_cap_gnd(sch, 136, 74, "C129", "100nF", mid_vref)
    tie_global_right(sch, (g(136), mid_vref[1]), "ADC_VREF", "output", 7.62)

    r121 = add_passive_v(sch, "Device:R", 132, 86, "R121", "100k 1%", "Resistor_SMD:R_0402_1005Metric")
    r122 = add_passive_v(sch, "Device:R", 132, 92, "R122", "100k 1%", "Resistor_SMD:R_0402_1005Metric")
    add_rail(sch, "+5V_USB_PROT", r121.pin_position("1"), 5.08)
    mid_vusb = r121.pin_position("2")
    wire(sch, mid_vusb, r122.pin_position("1"))
    add_gnd(sch, r122.pin_position("2"), 2.54)
    add_cap_gnd(sch, 136, 92, "C130", "100nF", mid_vusb)
    tie_global_right(sch, (g(136), mid_vusb[1]), "ADC_VUSB", "output", 7.62)

    return sch, boxes


# ==============================================================================
# PAGE 3: MCU CORE (HPM6360IPA + W25Q128 + XTAL + DCDC + DEBUG + LED)
# ==============================================================================
def build_mcu_core_sheet(parent_uuid: str) -> tuple[Schematic, list[tuple[float, float, float, float]]]:
    sch = make_sch(
        title="MCU Core: HPM6360IPA, XPI0 Flash, DCDC, Clock, Debug & Status LEDs",
        page="3",
        comment1="HPM6360IPA (U7A/B/C), W25Q128JVPIQ (PA00-05), 24MHz XTAL, DCDC 1.2V",
        parent_uuid=parent_uuid,
        sheet_file="02_mcu_core.kicad_sch",
        pwr_start=201,
    )
    boxes = [
        (17.78, 17.78, 226.06, 200.66),  # 2A: U7A + DCDC + XTAL + Boot/Reset + Flash + JTAG/UART0
        (17.78, 205.74, 226.06, 274.32), # 2B: Decoupling Capacitor Bank
        (231.14, 17.78, 355.60, 185.42), # 2C: U7B Peripheral Bus Mapping
        (231.14, 190.50, 294.64, 274.32),# 2D: U7C Unused GPIOs
        (360.68, 17.78, 401.32, 185.42), # 2E: Status LEDs
    ]

    sch.text_notes.append(("2A. HPM6360IPA Core, DCDC, 24MHz XTAL & XPI0 NOR Flash (PA00-PA05)", 20.32, 21.59))
    u7a = sch.add_symbol(
        "usb_bustool:HPM6360IPA",
        g(55),
        g(43),
        "U7",
        "HPM6360IPA",
        footprint="usb_bustool:LQFP-144-1EP_20x20mm_P0.5mm_EP5x5mm_ThermalVias_HPM6360",
        unit=1,
        snap=False,
    )

    top_3v3 = [u7a.pin_position(str(n)) for n in (32, 43, 46, 23, 12, 94, 120, 133, 61, 86)]
    top_bus_y = top_3v3[0][1] - 5.08
    for pt in top_3v3:
        wire(sch, pt, (pt[0], top_bus_y))
    wire(sch, (top_3v3[0][0], top_bus_y), (top_3v3[-1][0], top_bus_y))
    add_rail(sch, "+3V3", (top_3v3[4][0], top_bus_y), 5.08)

    top_ana = [u7a.pin_position(str(n)) for n in (87, 85)]
    for pt in top_ana:
        wire(sch, pt, (pt[0], top_bus_y))
    wire(sch, (top_ana[0][0], top_bus_y), (top_ana[1][0], top_bus_y))
    add_rail(sch, "+3V3_ANA", (top_ana[1][0], top_bus_y), 5.08)

    bot_gnd_y = u7a.pin_position("145")[1] + 5.08
    gnd_pts = [u7a.pin_position(str(n)) for n in (145, 30, 84)]
    for pt in gnd_pts:
        wire(sch, pt, (pt[0], bot_gnd_y))
    wire(sch, (gnd_pts[0][0], bot_gnd_y), (gnd_pts[-1][0], bot_gnd_y))
    add_gnd(sch, (gnd_pts[1][0], bot_gnd_y), 2.54)

    soc_bus_y = bot_gnd_y + 5.08
    soc_pts = [u7a.pin_position(str(n)) for n in (5, 18, 28, 55, 68, 77, 90, 104, 113, 126, 140)]
    for pt in soc_pts:
        wire(sch, pt, (pt[0], soc_bus_y))
    wire(sch, (soc_pts[0][0], soc_bus_y), (soc_pts[-1][0], soc_bus_y))
    wire(sch, (g(36), soc_bus_y), (soc_pts[0][0], soc_bus_y))
    add_rail(sch, "+1V2_SOC", (g(36), soc_bus_y), 2.54)

    lp_pt = u7a.pin_position("31")
    sns_pt = u7a.pin_position("29")
    l3 = add_passive_h(sch, "Device:L", 34, 29, "L3", "4.7uH 1.5A", "Inductor_SMD:L_1008_2520Metric")
    wire_ortho(sch, lp_pt, l3.pin_position("2"), horiz_first=False)
    v12_pt = (g(31), l3.pin_position("1")[1])
    wire(sch, l3.pin_position("1"), v12_pt)
    add_rail(sch, "+1V2_SOC", v12_pt, 5.08)
    add_pwr_flag(sch, (g(28), v12_pt[1]), 0, -5.08)
    wire(sch, (g(28), v12_pt[1]), v12_pt)
    wire_ortho(sch, (g(31), v12_pt[1]), sns_pt, horiz_first=False)

    pmc_pt, otp_pt = u7a.pin_position("41"), u7a.pin_position("39")
    # Step horizontally LEFT first away from U7A pin column (x=42) to x=35..34, then UP to caps at y_top=31!
    wire_ortho(sch, pmc_pt, (g(30), g(31)), horiz_first=True)
    wire(sch, (g(24), g(31)), (g(30), g(31)))
    add_cap_gnd(sch, 24, 31, "C209", "4.7uF", (g(24), g(31)), "Capacitor_SMD:C_0603_1608Metric")
    add_cap_gnd(sch, 27, 31, "C210", "100nF", (g(27), g(31)))

    # Drop to the cap bus in the empty x=18 column: x=20 is C212's own column, and a vertical
    # leg there would run over C212.2 / its GND and tie VDD_OTPCAP to GND.
    wire_ortho(sch, otp_pt, (g(18), g(30)), horiz_first=True)
    wire(sch, (g(16), g(30)), (g(20), g(30)))
    add_cap_gnd(sch, 16, 31, "C211", "4.7uF", (g(16), g(30)), "Capacitor_SMD:C_0603_1608Metric")
    add_cap_gnd(sch, 20, 31, "C212", "100nF", (g(20), g(30)))

    xi, xo = u7a.pin_position("88"), u7a.pin_position("89")
    y1 = sch.add_symbol(
        "Device:Crystal_GND24", g(21), g(48), "Y1", "24MHz 10ppm",
        footprint="Crystal:Crystal_SMD_2016-4Pin_2.0x1.6mm", snap=False,
    )
    wire_ortho(sch, xi, y1.pin_position("1"), horiz_first=True)
    wire_ortho(sch, xo, y1.pin_position("3"), horiz_first=True)
    add_gnd(sch, y1.pin_position("2"), 2.54)
    add_cap_gnd(sch, 15, 50, "C223", "12pF", y1.pin_position("1"))
    add_cap_gnd(sch, 27, 50, "C224", "12pF", y1.pin_position("3"))

    # Route RTC_XTALI/O out to x=39..40, down to y=60..61 (BELOW soc_bus_y=58!), then left on their
    # own rows and drop onto Y2 from above (sharing the y=63 pin row would short XTALI to XTALO).
    rxi, rxo = u7a.pin_position("44"), u7a.pin_position("45")
    y2 = sch.add_symbol(
        "Device:Crystal_GND24", g(21), g(63), "Y2", "32.768kHz DNP",
        footprint="Crystal:Crystal_SMD_2016-4Pin_2.0x1.6mm", dnp=True, in_bom=False, snap=False,
    )
    wire_ortho(sch, rxi, (g(39), g(60)), horiz_first=True)
    wire_ortho(sch, (g(39), g(60)), y2.pin_position("1"), horiz_first=True)
    wire_ortho(sch, rxo, (g(40), g(61)), horiz_first=True)
    wire_ortho(sch, (g(40), g(61)), y2.pin_position("3"), horiz_first=True)
    add_gnd(sch, y2.pin_position("2"), 2.54)

    rst_pt = u7a.pin_position("53")
    r205 = add_passive_v(sch, "Device:R", 34, 65, "R205", "10k", "Resistor_SMD:R_0402_1005Metric")
    add_rail(sch, "+3V3", r205.pin_position("1"), 2.54)
    # Come down the free x=35 column and enter R205.2 from the side; dropping straight down x=34
    # would pass over R205.1 and its +3V3 symbol and short RESETN to +3V3.
    rst_jog = (g(35), r205.pin_position("2")[1])
    wire_ortho(sch, rst_pt, rst_jog, horiz_first=True)
    wire(sch, rst_jog, r205.pin_position("2"))
    sw2 = sch.add_symbol("Switch:SW_Push", g(21), g(70), "SW2", "RESET", footprint="Button_Switch_SMD:SW_SPST_SKQG_WithoutStem", snap=False)
    wire_ortho(sch, r205.pin_position("2"), sw2.pin_position("2"), horiz_first=False)
    add_gnd(sch, sw2.pin_position("1"), 2.54)
    add_cap_gnd(sch, 30, 71, "C228", "100nF", sw2.pin_position("2"))
    tp3 = sch.add_symbol("Connector:TestPoint", g(28), g(68), "TP3", "RESETN", footprint="TestPoint:TestPoint_Pad_D1.0mm", snap=False)
    wire_ortho(sch, tp3.pin_position("1"), sw2.pin_position("2"), horiz_first=False)

    bkey_pt = u7a.pin_position("52")
    r206 = add_passive_v(sch, "Device:R", 37, 68, "R206", "10k", "Resistor_SMD:R_0402_1005Metric")
    add_rail(sch, "+3V3", r206.pin_position("1"), 2.54)
    # Same as RESETN: use the free x=38 column so BOOT_KEY never runs over R206.1 / +3V3.
    bkey_jog = (g(38), r206.pin_position("2")[1])
    wire_ortho(sch, bkey_pt, bkey_jog, horiz_first=True)
    wire(sch, bkey_jog, r206.pin_position("2"))
    sw3 = sch.add_symbol("Switch:SW_Push", g(21), g(76), "SW3", "BOOTLOADER_KEY", footprint="Button_Switch_SMD:SW_SPST_SKQG_WithoutStem", snap=False)
    wire_ortho(sch, r206.pin_position("2"), sw3.pin_position("2"), horiz_first=False)
    add_gnd(sch, sw3.pin_position("1"), 2.54)
    add_cap_gnd(sch, 30, 76, "C229", "100nF", sw3.pin_position("2"))

    b0_pt, b1_pt = u7a.pin_position("3"), u7a.pin_position("2")
    r203 = add_passive_v(sch, "Device:R", 14, 71, "R203", "10k", "Resistor_SMD:R_0402_1005Metric")
    r204 = add_passive_v(sch, "Device:R", 10, 73, "R204", "10k", "Resistor_SMD:R_0402_1005Metric")
    wire_ortho(sch, b0_pt, r203.pin_position("1"), horiz_first=True)
    wire_ortho(sch, b1_pt, r204.pin_position("1"), horiz_first=True)
    add_gnd(sch, r203.pin_position("2"), 2.54)
    add_gnd(sch, r204.pin_position("2"), 2.54)
    tp1 = sch.add_symbol("Connector:TestPoint", g(14), g(68), "TP1", "BOOT0", footprint="TestPoint:TestPoint_Pad_D1.0mm", snap=False)
    tp2 = sch.add_symbol("Connector:TestPoint", g(10), g(70), "TP2", "BOOT1", footprint="TestPoint:TestPoint_Pad_D1.0mm", snap=False)
    wire(sch, tp1.pin_position("1"), r203.pin_position("1"))
    wire(sch, tp2.pin_position("1"), r204.pin_position("1"))

    tie_global_right(sch, u7a.pin_position("91"), "USB_VBUS_SENS", "input", 7.62)
    tie_global_right(sch, u7a.pin_position("92"), "USB_DP", "bidirectional", 7.62)
    tie_global_right(sch, u7a.pin_position("93"), "USB_DN", "bidirectional", 7.62)

    u8 = sch.add_symbol(
        "Memory_Flash:W25Q128JVP", g(85), g(41), "U8", "W25Q128JVPIQ",
        footprint="Package_SON:WSON-8-1EP_6x5mm_P1.27mm_EP3.4x4mm", snap=False,
    )
    add_rail(sch, "+3V3", u8.pin_position("8"), 2.54)
    add_cap_gnd(sch, 88, 37, "C227", "100nF", (u8.pin_position("8")[0], u8.pin_position("8")[1] - 2.54))
    add_gnd(sch, u8.pin_position("4"), 2.54)
    wire_ortho(sch, u8.pin_position("9"), (u8.pin_position("4")[0], u8.pin_position("4")[1] + 2.54), horiz_first=False)

    wire(sch, u7a.pin_position("27"), u8.pin_position("1"))
    r202 = add_passive_v(sch, "Device:R", 77, 32, "R202", "10k", "Resistor_SMD:R_0402_1005Metric")
    add_rail(sch, "+3V3", r202.pin_position("1"), 2.54)
    wire_ortho(sch, r202.pin_position("2"), (g(77), u7a.pin_position("27")[1]), horiz_first=False)
    wire(sch, u7a.pin_position("22"), u8.pin_position("6"))
    wire(sch, u7a.pin_position("24"), u8.pin_position("5"))
    wire(sch, u7a.pin_position("26"), u8.pin_position("2"))
    wire(sch, u7a.pin_position("25"), u8.pin_position("3"))
    wire(sch, u7a.pin_position("21"), u8.pin_position("7"))

    # /WP (IO2) and /HOLD (IO3) 10k pull-ups to +3V3 (design doc 3.1), parked in the free area under
    # the JTAG test points. /HOLD is the bottom line, so it drops straight down from U8.7's pin tip
    # (x=81, clear of the TP texts). /WP sits above it and would have to cross /HOLD, so it is tied
    # with a sheet-local label placed in the gap right of the TP4 texts.
    sch.add_label("FL_WP", g(77), u8.pin_position("3")[1], snap=False)
    r211 = add_passive_v(sch, "Device:R", 76, 56, "R211", "10k", "Resistor_SMD:R_0402_1005Metric")
    add_rail(sch, "+3V3", r211.pin_position("1"), 2.54)
    tie_local_right(sch, r211.pin_position("2"), "FL_WP", 2.54)
    r212 = add_passive_v(sch, "Device:R", 84, 56, "R212", "10k", "Resistor_SMD:R_0402_1005Metric")
    add_rail(sch, "+3V3", r212.pin_position("1"), 2.54)
    wire_ortho(sch, u8.pin_position("7"), r212.pin_position("2"), horiz_first=False)

    tp_defs = [
        ("42", "TP4", "JTAG_TDO", 73),
        ("40", "TP5", "JTAG_TDI", 78),
        ("38", "TP6", "JTAG_TCK", 73),
        ("37", "TP7", "JTAG_TMS", 78),
        ("36", "TP8", "JTAG_TRST", 73),
        ("35", "TP9", "PWDG_RST", 78),
        ("34", "TP10", "UART0_TX", 73),
        ("33", "TP11", "UART0_RX", 78),
    ]
    for pnum, tref, tval, tx_g in tp_defs:
        pt = u7a.pin_position(pnum)
        tp = sch.add_symbol(
            "Connector:TestPoint", g(tx_g), pt[1], tref, tval,
            footprint="TestPoint:TestPoint_Pad_D1.0mm", snap=False,
        )
        wire(sch, pt, tp.pin_position("1"))
    tp12 = sch.add_symbol("Connector:TestPoint", g(75), g(71), "TP12", "TP_3V3", footprint="TestPoint:TestPoint_Pad_D1.0mm", snap=False)
    add_rail(sch, "+3V3", tp12.pin_position("1"), 2.54)
    tp13 = sch.add_symbol("Connector:TestPoint", g(81), g(71), "TP13", "TP_GND", footprint="TestPoint:TestPoint_Pad_D1.0mm", snap=False)
    add_gnd(sch, tp13.pin_position("1"), 2.54)

    # ---- 2B: Decoupling Capacitor Bank ----
    sch.text_notes.append(("2B. MCU Power Decoupling Array (+1V2_SOC, +3V3 VIO/VPMC/VBAT, +3V3_ANA)", 20.32, 209.55))
    soc_decap = [
        ("C201", "22uF 10V", "Capacitor_SMD:C_0603_1608Metric"),
        ("C202", "22uF 10V", "Capacitor_SMD:C_0603_1608Metric"),
        ("C203", "100nF", "Capacitor_SMD:C_0402_1005Metric"),
        ("C204", "100nF", "Capacitor_SMD:C_0402_1005Metric"),
        ("C205", "100nF", "Capacitor_SMD:C_0402_1005Metric"),
        ("C206", "100nF", "Capacitor_SMD:C_0402_1005Metric"),
        ("C207", "100nF", "Capacitor_SMD:C_0402_1005Metric"),
        ("C208", "100nF", "Capacitor_SMD:C_0402_1005Metric"),
    ]
    add_rail(sch, "+1V2_SOC", (g(12), g(90)), 2.54)
    wire(sch, (g(12), g(90)), (g(33), g(90)))
    for i, (cref, cval, cfp) in enumerate(soc_decap):
        add_cap_gnd(sch, 12 + i * 3, 92, cref, cval, (g(12 + i * 3), g(90)), cfp)

    v33_decap = [
        ("C213", "4.7uF", "Capacitor_SMD:C_0603_1608Metric"),
        ("C214", "100nF", "Capacitor_SMD:C_0402_1005Metric"),
        ("C215", "100nF", "Capacitor_SMD:C_0402_1005Metric"),
        ("C216", "100nF", "Capacitor_SMD:C_0402_1005Metric"),
        ("C217", "100nF", "Capacitor_SMD:C_0402_1005Metric"),
        ("C218", "100nF", "Capacitor_SMD:C_0402_1005Metric"),
        ("C219", "100nF", "Capacitor_SMD:C_0402_1005Metric"),
        ("C220", "100nF", "Capacitor_SMD:C_0402_1005Metric"),
    ]
    add_rail(sch, "+3V3", (g(42), g(90)), 2.54)
    wire(sch, (g(42), g(90)), (g(63), g(90)))
    for i, (cref, cval, cfp) in enumerate(v33_decap):
        add_cap_gnd(sch, 42 + i * 3, 92, cref, cval, (g(42 + i * 3), g(90)), cfp)

    add_rail(sch, "+3V3_ANA", (g(72), g(90)), 2.54)
    wire(sch, (g(72), g(90)), (g(76), g(90)))
    add_cap_gnd(sch, 72, 92, "C221", "1uF", (g(72), g(90)))
    add_cap_gnd(sch, 76, 92, "C222", "100nF", (g(76), g(90)))

    # ---- 2C: U7B Peripheral Bus Mapping ----
    sch.text_notes.append(("2C. HPM6360IPA Peripheral Buses & Control", 231.14, 21.59))
    u7b = sch.add_symbol(
        "usb_bustool:HPM6360IPA",
        g(115),
        g(41),
        "U7",
        "HPM6360IPA",
        footprint="usb_bustool:LQFP-144-1EP_20x20mm_P0.5mm_EP5x5mm_ThermalVias_HPM6360",
        unit=2,
        snap=False,
    )
    left_map = [
        (72, "I2C0_SCL", "bidirectional"),
        (71, "I2C0_SDA", "bidirectional"),
        (130, "I2C_PU_4K7", "output"),
        (129, "I2C_PU_2K2", "output"),
        (128, "I2C_EN", "output"),
        (127, "VREF_FAULT_N", "input"),
        (125, "DIG_OE", "output"),
        (66, "SPI3_CS0", "output"),
        (64, "SPI3_SCLK", "output"),
        (63, "SPI3_MOSI", "output"),
        (65, "SPI3_MISO", "input"),
        (59, "UART1_TXD", "output"),
        (58, "UART1_RXD", "input"),
        (76, "GPTMR2_PWM", "output"),
        (80, "GPTMR2_CAP", "input"),
        (50, "CAN1_TXD", "output"),
        (49, "CAN1_RXD", "input"),
        (112, "CAN1_STB", "output"),
        (103, "LIN_TXD", "output"),
        (102, "LIN_RXD", "input"),
        (69, "ADC_VREF", "input"),
        (67, "ADC_VUSB", "input"),
    ]
    for pnum, gname, shape in left_map:
        tie_global_left(sch, u7b.pin_position(str(pnum)), gname, shape, 5.08)

    right_gpio = [
        (19, "GPIO_D0", "bidirectional"),
        (143, "GPIO_D1", "bidirectional"),
        (78, "GPIO_D2", "bidirectional"),
        (75, "GPIO_D3", "bidirectional"),
        (74, "GPIO_D4", "bidirectional"),
        (73, "GPIO_D5", "bidirectional"),
        (57, "GPIO_D6", "bidirectional"),
        (56, "GPIO_D7", "bidirectional"),
        (124, "GPIO_DIR0", "output"),
        (123, "GPIO_DIR1", "output"),
        (122, "GPIO_DIR2", "output"),
        (121, "GPIO_DIR3", "output"),
        (119, "GPIO_DIR4", "output"),
        (118, "GPIO_DIR5", "output"),
        (117, "GPIO_DIR6", "output"),
        (116, "GPIO_DIR7", "output"),
    ]
    for pnum, gname, shape in right_gpio:
        tie_global_right(sch, u7b.pin_position(str(pnum)), gname, shape, 5.08)

    sch.text_notes.append(("2E. Status LEDs", 363.22, 21.59))
    led_defs = [
        ("D4", "SYS GRN", "R207", 8),
        ("D5", "BUS BLU", "R208", 7),
        ("D6", "ERR RED", "R209", 6),
    ]
    for idx, (dref, dval, rref, pnum) in enumerate(led_defs):
        y_g = 28 + idx * 10
        d = add_passive_h(sch, "Device:LED", 148, y_g, dref, dval, "LED_SMD:LED_0402_1005Metric", rotation=0)
        r = add_passive_h(sch, "Device:R", 153, y_g, rref, "1k", "Resistor_SMD:R_0402_1005Metric")
        add_rail(sch, "+3V3", r.pin_position("2"), 5.08)
        wire(sch, d.pin_position("2"), r.pin_position("1"))
        tie_local_left(sch, d.pin_position("1"), f"LED_N_{dval.split()[0]}", 5.08)
        tie_local_right(sch, u7b.pin_position(str(pnum)), f"LED_N_{dval.split()[0]}", 7.62)

    d3 = add_passive_h(sch, "Device:LED", 148, 58, "D3", "PWR GRN", "LED_SMD:LED_0402_1005Metric", rotation=0)
    r210 = add_passive_h(sch, "Device:R", 153, 58, "R210", "1k", "Resistor_SMD:R_0402_1005Metric")
    add_gnd(sch, d3.pin_position("1"), 2.54)
    wire(sch, d3.pin_position("2"), r210.pin_position("1"))
    add_rail(sch, "+3V3", r210.pin_position("2"), 5.08)

    sch.text_notes.append(("2D. U7C Unused GPIOs (NoConnect)", 231.14, 194.31))
    u7c = sch.add_symbol(
        "usb_bustool:HPM6360IPA",
        g(103),
        g(92),
        "U7",
        "HPM6360IPA",
        footprint="usb_bustool:LQFP-144-1EP_20x20mm_P0.5mm_EP5x5mm_ThermalVias_HPM6360",
        unit=3,
        snap=False,
    )
    u7c_nums = {
        p.number for p in u7c.symbol_def.pins if getattr(p, "unit", 1) == 3
    }
    for num in sorted(u7c_nums, key=int):
        sch.add_no_connect(*u7c.pin_position(num))

    return sch, boxes


# ==============================================================================
# PAGE 4: BLOCK A (I2C) + BLOCK B (SPI3 / UART1 / PWM / 8x GPIO)
# ==============================================================================
def build_i2c_digital_fe_sheet(parent_uuid: str) -> tuple[Schematic, list[tuple[float, float, float, float]]]:
    sch = make_sch(
        title="Block A (I2C Frontend) & Block B (SPI3 / UART1 / PWM / 8x GPIO)",
        page="4",
        comment1="PCA9617A + TMUX1112; TXU0304 + TXU0204 + 8x SN74LXC1T45 + 2x12 HDR",
        parent_uuid=parent_uuid,
        sheet_file="03_i2c_digital_fe.kicad_sch",
        pwr_start=301,
    )
    boxes = [
        (17.78, 17.78, 144.78, 274.32),  # Block A
        (149.86, 17.78, 297.18, 134.62), # Block B1: SPI3 + UART1/PWM
        (149.86, 139.70, 297.18, 274.32),# Block B2: 8x SN74LXC1T45DCK
        (302.26, 17.78, 401.32, 256.54), # Block B3: ESD + J3 2x12 Header
    ]

    # ---- BLOCK A: I2C Frontend ----
    sch.text_notes.append(("BLOCK A (Always Populated): PCA9617A + TMUX1112RSV + ESD + JST-GH 4P", 20.32, 21.59))
    u9 = sch.add_symbol(
        "usb_bustool:PCA9617ADP", g(32), g(28), "U9", "PCA9617ADP",
        footprint="Package_SO:MSOP-8_3x3mm_P0.65mm", snap=False,
    )
    vcca9, vccb9 = u9.pin_position("1"), u9.pin_position("8")
    vcca9_top = (g(26), vcca9[1] - 5.08)
    wire_ortho(sch, vcca9, vcca9_top, horiz_first=False)
    add_rail(sch, "VREF_BUS", vcca9_top, 2.54)
    add_cap_gnd(sch, 23, 21, "C302", "100nF", vcca9_top)

    vccb9_top = (g(38), vccb9[1] - 5.08)
    wire_ortho(sch, vccb9, vccb9_top, horiz_first=False)
    add_rail(sch, "+3V3", vccb9_top, 2.54)
    add_cap_gnd(sch, 41, 21, "C301", "100nF", vccb9_top)
    add_gnd(sch, u9.pin_position("4"), 2.54)

    tie_global_right(sch, u9.pin_position("7"), "I2C0_SCL", "bidirectional", 10.16)
    tie_global_right(sch, u9.pin_position("6"), "I2C0_SDA", "bidirectional", 10.16)
    r301 = add_passive_v(sch, "Device:R", 45, 21, "R301", "2.2k", "Resistor_SMD:R_0402_1005Metric")
    r302 = add_passive_v(sch, "Device:R", 48, 22, "R302", "2.2k", "Resistor_SMD:R_0402_1005Metric")
    add_rail(sch, "+3V3", r301.pin_position("1"), 2.54)
    add_rail(sch, "+3V3", r302.pin_position("1"), 2.54)
    wire_ortho(sch, (u9.pin_position("7")[0] + 5.08, u9.pin_position("7")[1]), r301.pin_position("2"), horiz_first=True)
    wire_ortho(sch, (u9.pin_position("6")[0] + 5.08, u9.pin_position("6")[1]), r302.pin_position("2"), horiz_first=True)

    tie_global_right(sch, u9.pin_position("5"), "I2C_EN", "input", 10.16)
    r303 = add_passive_v(sch, "Device:R", 45, 32, "R303", "10k", "Resistor_SMD:R_0402_1005Metric")
    wire_ortho(sch, (u9.pin_position("5")[0] + 5.08, u9.pin_position("5")[1]), r303.pin_position("1"), horiz_first=True)
    add_gnd(sch, r303.pin_position("2"), 2.54)

    r304 = add_passive_h(sch, "Device:R", 19, 27, "R304", "0R", "Resistor_SMD:R_0402_1005Metric")
    r305 = add_passive_h(sch, "Device:R", 19, 29, "R305", "0R", "Resistor_SMD:R_0402_1005Metric")
    wire_ortho(sch, u9.pin_position("2"), r304.pin_position("2"), horiz_first=True)
    wire_ortho(sch, u9.pin_position("3"), r305.pin_position("2"), horiz_first=True)
    tie_global_left(sch, r304.pin_position("1"), "I2C_EXT_SCL", "bidirectional", 5.08)
    tie_global_left(sch, r305.pin_position("1"), "I2C_EXT_SDA", "bidirectional", 5.08)

    u10 = sch.add_symbol(
        "usb_bustool:TMUX1112RSV", g(32), g(58), "U10", "TMUX1112RSV",
        footprint="Package_DFN_QFN:UQFN-16_1.8x2.6mm_P0.4mm", snap=False,
    )
    vdd10 = u10.pin_position("11")
    vdd10_top = (vdd10[0], vdd10[1] - 5.08)
    wire(sch, vdd10, vdd10_top)
    add_rail(sch, "VREF_BUS", vdd10_top, 2.54)
    add_cap_gnd(sch, 37, 49, "C303", "100nF", vdd10_top)
    add_gnd(sch, u10.pin_position("3"), 2.54)

    s_bus_x = g(24)
    for pnum in ("1", "12", "9", "4"):
        wire(sch, u10.pin_position(pnum), (s_bus_x, u10.pin_position(pnum)[1]))
    s4_bot = (s_bus_x, u10.pin_position("4")[1] + 5.08)
    wire(sch, (s_bus_x, u10.pin_position("1")[1]), s4_bot)
    add_rail(sch, "VREF_BUS", s4_bot, 0.0)

    sel1, sel2 = u10.pin_position("15"), u10.pin_position("14")
    sel3, sel4 = u10.pin_position("7"), u10.pin_position("6")
    wire(sch, sel1, (g(23), sel1[1]))
    wire_ortho(sch, sel2, (g(23), sel1[1]), horiz_first=True)
    pu47_pt = (g(17), g(51))
    wire_ortho(sch, (g(23), sel1[1]), pu47_pt, horiz_first=False)
    r306 = add_passive_v(sch, "Device:R", 17, 51, "R306", "10k", "Resistor_SMD:R_0402_1005Metric")
    add_gnd(sch, r306.pin_position("2"), 2.54)
    tie_global_left(sch, r306.pin_position("1"), "I2C_PU_4K7", "input", 5.08)

    wire(sch, sel3, (g(21), sel3[1]))
    wire_ortho(sch, sel4, (g(21), sel3[1]), horiz_first=True)
    pu22_pt = (g(17), g(60))
    wire_ortho(sch, (g(21), sel3[1]), pu22_pt, horiz_first=False)
    r307 = add_passive_v(sch, "Device:R", 17, 60, "R307", "10k", "Resistor_SMD:R_0402_1005Metric")
    add_gnd(sch, r307.pin_position("2"), 2.54)
    tie_global_left(sch, r307.pin_position("1"), "I2C_PU_2K2", "input", 5.08)

    # Each D pin gets its own jog column (last field) so no vertical leg runs over another
    # resistor's pin; a shared x=40 column tied D3 to D4 (SCL-SDA coupled through R310+R311).
    pu_cfg = [
        ("16", "R308", "4.7k", "I2C_EXT_SCL", 52, 38),
        ("13", "R309", "4.7k", "I2C_EXT_SDA", 55, 38),
        ("8",  "R310", "2.2k", "I2C_EXT_SCL", 58, 39),
        ("5",  "R311", "2.2k", "I2C_EXT_SDA", 61, 38),
    ]
    for dpin, rref, rval, netname, ry_g, jog_g in pu_cfg:
        dp = u10.pin_position(dpin)
        r = add_passive_h(sch, "Device:R", 40, ry_g, rref, rval, "Resistor_SMD:R_0402_1005Metric")
        rp1 = r.pin_position("1")
        wire(sch, dp, (g(jog_g), dp[1]))
        wire(sch, (g(jog_g), dp[1]), (g(jog_g), rp1[1]))
        wire(sch, (g(jog_g), rp1[1]), rp1)
        tie_global_right(sch, r.pin_position("2"), netname, "bidirectional", 5.08)

    # I2C ESD (D7, D8 vertical on exact 2.54mm grid via add_passive_v) & J2 JST-GH 4P
    d7 = add_passive_v(sch, "Diode:PESD5V0S1UL", 20, 80, "D7", "PESD5V0S1UL", "Diode_SMD:D_SOD-882", rotation=90)
    d8 = add_passive_v(sch, "Diode:PESD5V0S1UL", 26, 80, "D8", "PESD5V0S1UL", "Diode_SMD:D_SOD-882", rotation=90)
    add_gnd(sch, d7.pin_position("2"), 2.54)
    add_gnd(sch, d8.pin_position("2"), 2.54)
    tie_global_left(sch, d7.pin_position("1"), "I2C_EXT_SCL", "bidirectional", 5.08)
    tie_global_right(sch, d8.pin_position("1"), "I2C_EXT_SDA", "bidirectional", 5.08)

    j2 = sch.add_symbol(
        "Connector_Generic:Conn_01x04", g(44), g(94), "J2", "JST-GH 4P",
        footprint="Connector_JST:JST_GH_SM04B-GHS-TB_1x04-1MP_P1.25mm_Horizontal", snap=False,
    )
    # J2.1 is fed through the page-5 output protection (block A3), not straight from VREF_BUS (review N1).
    add_rail(sch, "VREF_J2", (j2.pin_position("1")[0] - 5.08, j2.pin_position("1")[1]), 2.54)
    wire(sch, (j2.pin_position("1")[0] - 5.08, j2.pin_position("1")[1]), j2.pin_position("1"))
    tie_global_left(sch, j2.pin_position("2"), "I2C_EXT_SCL", "bidirectional", 5.08)
    tie_global_left(sch, j2.pin_position("3"), "I2C_EXT_SDA", "bidirectional", 5.08)
    add_gnd(sch, j2.pin_position("4"), 5.08)

    # ---- BLOCK A2: VREF_EXT input protection (review H1, decided 2026-12-01) ----
    # J3.1 VREF_EXT -> F3 PTC -> D15 bidirectional TVS -> Q1/Q2 back-to-back PMOS (common source VX_S,
    # common gate VX_G; Q1 blocks reverse polarity, Q2 blocks over-voltage) -> R338 -> VREF_EXT_PROT
    # -> SW1 EXT. OVP: U23 senses VREF_EXT_PROT through R339/R340 (trip 2.5 V x 2.24 = ~5.6 V, i.e. above a
    # 5 V +5 % target and, with overshoot, below TMUX1112's 6.0 V abs max); above it U23 sinks, Q3 shorts VX_G to VX_S and both FETs turn off. Sensing the output
    # (not VX_S) avoids chattering on Q1's body-diode drop. D16 clamps VGS during a fault, R337 holds
    # the gate low (FETs on) in normal operation.
    # Parts verified against maker datasheets (review report 11.6): Bourns MF-PSMF010/24X-2 (24 V),
    # TI TSD15C (VRWM 15 V), Diodes DMG2305UX (RDS(on) <= 200 mOhm @ VGS -1.8 V, VGSS +/-8 V; SOT-23 G=1 S=2 D=3,
    # same pinout as the DMG2301L symbol), onsemi MM3Z6V8 (6.65-6.93 V), TI ATL431BI (DBZ: K=1 REF=2 A=3).
    A2_PTC = ("MF-PSMF010/24X-2", "Fuse:Fuse_0805_2012Metric")
    A2_TVS = ("TSD15CDYFR", "Diode_SMD:D_SOD-323")
    A2_FET = ("Transistor_FET:DMG2301L", "DMG2305UX-7", "Package_TO_SOT_SMD:SOT-23")
    A2_ZEN = ("MM3Z6V8ST1G", "Diode_SMD:D_SOD-323")
    A2_REF = ("Reference_Voltage:TL431DBZ", "ATL431BIDBZR")
    # No sub-box: a frame here would cut through J2's labels; the heading marks the block.
    sch.text_notes.append(("A2. VREF_EXT input protection (J3.1 -> SW1 EXT): reverse polarity + OVP ~5.6 V", 21.59, 214.63))
    vin = (g(10), g(89))
    add_rail(sch, "VREF_EXT", vin, 2.54)
    add_pwr_flag(sch, (g(11), g(89)), 0, -2.54)
    f3 = add_passive_h(sch, "Device:Polyfuse", 12, 89, "F3", A2_PTC[0], A2_PTC[1])
    wire(sch, vin, f3.pin_position("1"))
    d15 = add_passive_v(sch, "Device:D_TVS", 16, 89, "D15", A2_TVS[0], A2_TVS[1], rotation=90)
    d15_top, d15_bot = sorted((d15.pin_position("1"), d15.pin_position("2")), key=lambda p: p[1])
    add_gnd(sch, d15_bot, 2.54)
    q1 = sch.add_symbol(A2_FET[0], g(20), g(90), "Q1", A2_FET[1], footprint=A2_FET[2], rotation=90, snap=False)
    q2 = sch.add_symbol(A2_FET[0], g(27), g(90), "Q2", A2_FET[1], footprint=A2_FET[2], rotation=90, snap=False)
    q2.mirror = "y"
    wire(sch, f3.pin_position("2"), q1.pin_position("3"))           # VX_IN -> Q1 drain (passes the D15 tap)
    wire(sch, q1.pin_position("2"), q2.pin_position("2"))           # common source VX_S
    gate_y = g(94)
    wire(sch, q1.pin_position("1"), (q1.pin_position("1")[0], gate_y))
    wire(sch, q2.pin_position("1"), (q2.pin_position("1")[0], gate_y))
    wire(sch, (q1.pin_position("1")[0], gate_y), (g(29), gate_y))   # common gate VX_G
    sch.add_label("VX_G", g(29), gate_y, snap=False)
    d16 = add_passive_v(sch, "Device:D_Zener", 23, 89, "D16", A2_ZEN[0], A2_ZEN[1], rotation=270)
    wire(sch, d16.pin_position("2"), (g(23), gate_y))               # zener K on VX_S, A to VX_G
    r337 = add_passive_v(sch, "Device:R", 25, 94, "R337", "100k", "Resistor_SMD:R_0402_1005Metric")
    add_gnd(sch, r337.pin_position("2"), 2.54)
    wire(sch, (g(24), q1.pin_position("2")[1]), (g(24), g(88)))     # VX_S label stub
    sch.add_label("VX_S", g(24), g(88), snap=False)
    # 1206 anti-surge (review N2 follow-up): with C324 = 10 uF a +15 V J3 hot-plug puts ~1.4 A / ~0.7 mJ through
    # R338 (and ~0.45 A on a normal 5 V plug-in) -- too much for an 0402. Pulse rating to confirm with the chosen part.
    r338 = add_passive_h(sch, "Device:R", 30, 89, "R338", "10R 1% anti-surge", "Resistor_SMD:R_1206_3216Metric")
    wire(sch, q2.pin_position("3"), r338.pin_position("1"))
    vout = (g(35), g(89))
    wire(sch, r338.pin_position("2"), vout)
    add_rail(sch, "VREF_EXT_PROT", vout, 2.54)
    add_pwr_flag(sch, (g(36), g(89)), 0, -2.54)
    wire(sch, vout, (g(36), g(89)))
    # 10 uF (was 1 uF): with U25 now behind this node, R338 x C324 = 100 us keeps VREF_EXT_PROT below U25's 6 V
    # VIN limit during a J3 hot-plug even when SW1 is not on EXT (review N2).
    add_cap_gnd(sch, 33, 91, "C324", "10uF 10V", (g(33), g(89)), "Capacitor_SMD:C_0805_2012Metric")

    # OVP detector (row 3)
    r339 = add_passive_v(sch, "Device:R", 11, 98, "R339", "124k 1%", "Resistor_SMD:R_0402_1005Metric")
    r340 = add_passive_v(sch, "Device:R", 11, 102, "R340", "100k 1%", "Resistor_SMD:R_0402_1005Metric")
    add_rail(sch, "VREF_EXT_PROT", r339.pin_position("1"), 2.54)
    wire(sch, r339.pin_position("2"), r340.pin_position("1"))
    add_gnd(sch, r340.pin_position("2"), 2.54)
    u23 = sch.add_symbol(A2_REF[0], g(15), g(102), "U23", A2_REF[1], footprint="Package_TO_SOT_SMD:SOT-23", snap=False)
    wire(sch, u23.pin_position("2"), (r339.pin_position("2")[0], u23.pin_position("2")[1]))   # REF -> divider
    add_gnd(sch, u23.pin_position("3"), 2.54)                                                  # anode
    r341 = add_passive_h(sch, "Device:R", 17, 102, "R341", "10k", "Resistor_SMD:R_0402_1005Metric")
    wire(sch, u23.pin_position("1"), r341.pin_position("1"))                                   # cathode
    q3 = sch.add_symbol("Transistor_BJT:MMBT3906", g(23), g(102), "Q3", "MMBT3906", footprint="Package_TO_SOT_SMD:SOT-23", snap=False)
    wire(sch, r341.pin_position("2"), q3.pin_position("1"))                                    # base
    wire(sch, q3.pin_position("3"), (q3.pin_position("3")[0], g(99)))                          # collector
    sch.add_label("VX_G", q3.pin_position("3")[0], g(99), snap=False)
    r342 = add_passive_v(sch, "Device:R", 21, 102, "R342", "10k", "Resistor_SMD:R_0402_1005Metric")
    e_stub = (q3.pin_position("2")[0], g(105))
    wire(sch, q3.pin_position("2"), e_stub)                                                    # emitter
    wire(sch, r342.pin_position("2"), e_stub)
    wire(sch, e_stub, (e_stub[0] + 2.54, e_stub[1]))
    sch.add_label("VX_S", e_stub[0] + 2.54, e_stub[1], snap=False)

    # ---- BLOCK B1: TXU0304BQA (SPI3) & TXU0204BQA (UART1 + PWM/CAP) ----
    sch.text_notes.append(("BLOCK B1 (DNP-Trimmable): SPI3 (TXU0304BQA) & UART1/PWM (TXU0204BQA)", 152.40, 21.59))
    # U11 at (g(84), g(22)) -> VCCA at y_g=15, OE at y_g=17, A1..A4Y at y_g=19..25
    u11 = sch.add_symbol(
        "Logic_LevelTranslator:TXU0304BQA", g(84), g(22), "U11", "TXU0304BQA",
        footprint="Package_DFN_QFN:DHWQFN-14-1EP_2.5x3mm_P0.5mm_EP1x1.5mm", snap=False,
    )
    vcca11 = u11.pin_position("1")
    vccb11 = u11.pin_position("14")
    wire_ortho(sch, vcca11, (g(78), vcca11[1] - 2.54), horiz_first=False)
    add_rail(sch, "+3V3", (g(78), vcca11[1] - 2.54), 2.54)
    # Place C304 LEFT at x=75, y_top=14? No, OE wire is at y_g=17! Place C304 at x=75, y_top=11 -> GND at y=15 (ABOVE OE at y=17!)
    # Check: vcca11 y_g = 22 - 7 = 15, so vcca11[1] - 2.54 = g(14). C304 at x=75, y_top=11 has pin2=g(14) -> put C304 RIGHT at x=94 or ABOVE?
    # Even simpler: place C304 to the FAR LEFT at x=64, y_top=12 -> pin1=12, pin2=15, GND=16, while OE wire at y=17 goes ONLY from x=80 left to x=70! Zero overlap!
    wire(sch, (g(78), vcca11[1] - 2.54), (g(64), vcca11[1] - 2.54))
    add_cap_gnd(sch, 64, 15, "C304", "100nF", (g(64), vcca11[1] - 2.54))  # Wait: at x=64, global labels SPI3_CS0 stop at x=71; C304 at x=64 y=15..19 is completely clear!

    wire_ortho(sch, vccb11, (g(90), vccb11[1] - 2.54), horiz_first=False)
    add_rail(sch, "VREF_BUS", (g(90), vccb11[1] - 2.54), 2.54)
    wire(sch, (g(90), vccb11[1] - 2.54), (g(109), vccb11[1] - 2.54))
    add_cap_gnd(sch, 109, 15, "C305", "100nF", (g(109), vccb11[1] - 2.54))

    add_gnd(sch, u11.pin_position("7"), 2.54)
    wire_ortho(sch, u11.pin_position("15"), (u11.pin_position("7")[0], u11.pin_position("7")[1] + 2.54), horiz_first=False)

    oe11 = u11.pin_position("8")
    tie_global_left(sch, oe11, "DIG_OE", "input", 10.16)
    r312 = add_passive_h(sch, "Device:R", 71, 16, "R312", "10k", "Resistor_SMD:R_0402_1005Metric")
    wire_ortho(sch, (oe11[0] - 5.08, oe11[1]), r312.pin_position("2"), horiz_first=False)
    add_gnd(sch, r312.pin_position("1"), 2.54)

    tie_global_left(sch, u11.pin_position("2"), "SPI3_CS0", "input", 10.16)
    tie_global_left(sch, u11.pin_position("3"), "SPI3_SCLK", "input", 10.16)
    tie_global_left(sch, u11.pin_position("4"), "SPI3_MOSI", "input", 10.16)
    tie_global_left(sch, u11.pin_position("5"), "SPI3_MISO", "output", 10.16)

    for pin, rref, net, sh in [
        ("13", "R313", "EXT_SPI_CS0", "output"),
        ("12", "R314", "EXT_SPI_SCK", "output"),
        ("11", "R315", "EXT_SPI_MOSI", "output"),
        ("10", "R316", "EXT_SPI_MISO", "input"),
    ]:
        bp = u11.pin_position(pin)
        r = add_passive_h(sch, "Device:R", 92, round(bp[1] / GRID), rref, "22R", "Resistor_SMD:R_0402_1005Metric")
        wire(sch, bp, r.pin_position("1"))
        tie_global_right(sch, r.pin_position("2"), net, sh, 5.08)

    # U12 TXU0204BQA at (g(84), g(43))
    u12 = sch.add_symbol(
        "usb_bustool:TXU0204BQA", g(84), g(43), "U12", "TXU0204BQA",
        footprint="Package_DFN_QFN:DHWQFN-14-1EP_2.5x3mm_P0.5mm_EP1x1.5mm", snap=False,
    )
    vcca12, vccb12 = u12.pin_position("1"), u12.pin_position("14")
    wire_ortho(sch, vcca12, (g(78), vcca12[1] - 2.54), horiz_first=False)
    add_rail(sch, "+3V3", (g(78), vcca12[1] - 2.54), 2.54)
    wire(sch, (g(78), vcca12[1] - 2.54), (g(64), vcca12[1] - 2.54))
    add_cap_gnd(sch, 64, 36, "C306", "100nF", (g(64), vcca12[1] - 2.54))

    wire_ortho(sch, vccb12, (g(90), vccb12[1] - 2.54), horiz_first=False)
    add_rail(sch, "VREF_BUS", (g(90), vccb12[1] - 2.54), 2.54)
    wire(sch, (g(90), vccb12[1] - 2.54), (g(109), vccb12[1] - 2.54))
    add_cap_gnd(sch, 109, 36, "C307", "100nF", (g(109), vccb12[1] - 2.54))

    add_gnd(sch, u12.pin_position("7"), 2.54)
    wire_ortho(sch, u12.pin_position("15"), (u12.pin_position("7")[0], u12.pin_position("7")[1] + 2.54), horiz_first=False)

    tie_global_left(sch, u12.pin_position("8"), "DIG_OE", "input", 10.16)
    tie_global_left(sch, u12.pin_position("2"), "UART1_TXD", "input", 10.16)
    tie_global_left(sch, u12.pin_position("3"), "GPTMR2_PWM", "input", 10.16)
    tie_global_left(sch, u12.pin_position("4"), "UART1_RXD", "output", 10.16)
    tie_global_left(sch, u12.pin_position("5"), "GPTMR2_CAP", "output", 10.16)

    for pin, rref, net, sh in [
        ("13", "R317", "EXT_UART_TXD", "output"),
        ("12", "R318", "EXT_PWM_OUT", "output"),
        ("11", "R319", "EXT_UART_RXD", "input"),
        ("10", "R320", "EXT_PWM_CAP", "input"),
    ]:
        bp = u12.pin_position(pin)
        r = add_passive_h(sch, "Device:R", 92, round(bp[1] / GRID), rref, "22R", "Resistor_SMD:R_0402_1005Metric")
        wire(sch, bp, r.pin_position("1"))
        tie_global_right(sch, r.pin_position("2"), net, sh, 5.08)

    # ---- BLOCK B2: 8x SN74LXC1T45DCK (2 columns x 4 rows) ----
    sch.text_notes.append(("BLOCK B2 (DNP-Trimmable): 8x Single-Bit SN74LXC1T45DCK (Independent DIR0..DIR7)", 152.40, 143.51))
    for i in range(8):
        col = i // 4
        row = i % 4
        ux_g = 73 + col * 30
        uy_g = 64 + row * 11
        u_g = sch.add_symbol(
            "usb_bustool:SN74LXC1T45DCK", g(ux_g), g(uy_g), f"U{13+i}", "SN74LXC1T45DCK",
            footprint="Package_TO_SOT_SMD:SOT-363_SC-70-6", snap=False,
        )
        vcca_p = u_g.pin_position("1")
        vccb_p = u_g.pin_position("6")
        add_rail(sch, "+3V3", vcca_p, 2.54)
        add_rail(sch, "VREF_BUS", vccb_p, 2.54)
        add_gnd(sch, u_g.pin_position("2"), 2.54)

        # Decoupling caps: put cleanly at ux_g+12 (right side) & ux_g-12 (left? No, put caps at ux_g+5 y_top=uy_g-1??
        # Let's check exact coordinates!
        # U_g center is (ux_g, uy_g). VCCA is (ux_g-1, uy_g-3). VCCB is (ux_g+1, uy_g-3).
        # Left pins: DIR at (ux_g-4, uy_g), A at (ux_g-4, uy_g+1). Right pin: B at (ux_g+4, uy_g).
        # Put C_VCCA to the LEFT at x=ux_g-7? No, DIR global label is there!
        # Put BOTH C_VCCA and C_VCCB in the EMPTY space at RIGHT-BOTTOM or ABOVE next row?
        # Wait: at y = uy_g + 2..5 (RIGHT below U_g), GND pin is at (ux_g, uy_g+3)!
        # Wait: (ux_g+5, uy_g+3) is BELOW R_ser (y=uy_g) and RIGHT of U_g!
        # Even cleaner: put C308..315 (+3V3) at x = ux_g - 5, y_top = uy_g - 5 -> pin1 = uy_g - 5, pin2 = uy_g - 2 -> GND at uy_g - 1 (WAIT: uy_g - 1 is ABOVE DIR=uy_g? Only 2.54mm away! Still safe at x=ux_g-5? No: DIR wire goes from ux_g-4 left through ux_g-5 at y=uy_g, so GND at (ux_g-5, uy_g-1) is 2.54mm ABOVE DIR wire -> ZERO touch!)
        # Check row spacing: uy_g - 5 on row 1 = 64+11-5 = 70, while row 0 GND is 64+4 = 68 -> 5mm apart!
        # WAIT: earlier why did C308..C315 short GPIO_D0..7? Because earlier we had y_top = uy_g - 3 (pin2 = uy_g, GND = uy_g + 1)!!
        # Moving y_top to uy_g - 6 -> pin1 = uy_g - 6, pin2 = uy_g - 3, GND = uy_g - 2? Wait: row-1 uy_g - 6 = 69, row-0 U_g GND = 64+4=68. Tight!
        # Put C_VCCA & C_VCCB horizontally ABOVE or use uy_g row step = 12 (63, 75, 87, 99 -> plenty of room!):
        # Look: with uy_g = 64, 75, 86, 97 and C_VCCA at x=ux_g-4, y_top=uy_g-6? Wait: DIR resistor is ALSO above!
        # EVEN CLEANER: Put R_{321+i} (10k PD on DIR) HORIZONTALLY at y_g=uy_g-1, x_left=ux_g-9 -> GND at x=ux_g-9, y=uy_g! Wait: DIR stub is at y=uy_g, x=ux_g-4..ux_g-6 -> x=ux_g-9 is to the LEFT of DIR global label!
        # Wait: look how much space is in `ux_g + 6`..`ux_g + 15`!
        # In column 0 (`ux_g=73`), x_g spans `60..87` (each column is 28 grids wide!).
        # Inside `U_g`, `VCCA` can wire LEFT 1 grid (`ux_g-2`)? No, `vcca_p` is at `ux_g-1, uy_g-3`, `+3V3` is at `uy_g-4`! Put C_VCCA at `(ux_g - 2, uy_g - 5)`? No!
        # Put C_VCCA and C_VCCB in a tidy dedicated decoupling row at top of Block B2 (`y=147 mm` = `g(58)`) OR beside each IC where NOTHING crosses!
        # YES!! Put C308..C315 (+3V3) and C316..C323 (VREF_BUS) in a dedicated decoupling strip at the TOP of Block B2 (`y_top=103`? No, bottom `y_top=105`? Wait: row 3 `uy_g=97` ends at `y=101`, `101..107` is empty? Actually `274.32mm = g(108)`, `139.7mm = g(55)`!).
        # Wait: `g(58)..g(106)` = 48 grids vertical! Row pitch 10 grids (`64, 74, 84, 94`) ends at `94+4=98`, leaving `g(58)..g(61)` or `g(101)..g(106)` completely empty for neat decoupling caps OR put caps right at `(ux_g+3, uy_g+2)` (`VREF_BUS` via small rail) — actually a neat decoupling strip at `y_g = 102..106` inside Block B2 has ZERO crossing wires, 100% readable, and standard KiCad practice!
        dir_p = u_g.pin_position("5")
        tie_global_left(sch, dir_p, f"GPIO_DIR{i}", "input", 7.62)
        r_pd = add_passive_h(sch, "Device:R", ux_g - 10, uy_g - 2, f"R{321+i}", "10k", "Resistor_SMD:R_0402_1005Metric")
        wire_ortho(sch, (dir_p[0] - 2.54, dir_p[1]), r_pd.pin_position("2"), horiz_first=False)
        add_gnd(sch, r_pd.pin_position("1"), 2.54)

        tie_global_left(sch, u_g.pin_position("3"), f"GPIO_D{i}", "bidirectional", 7.62)

        bp = u_g.pin_position("4")
        r_ser = add_passive_h(sch, "Device:R", round(bp[0] / GRID) + 1, round(bp[1] / GRID), f"R{329+i}", "22R", "Resistor_SMD:R_0402_1005Metric")
        wire(sch, bp, r_ser.pin_position("1"))
        tie_global_right(sch, r_ser.pin_position("2"), f"EXT_GPIO_D{i}", "bidirectional", 5.08)
        # Review M7 (2026-12-01): weak pull-down on the connector side so a floating J3 GPIO pin does not
        # leave the 1T45 B input undefined (SCES934A 8.3.1.1: internal 100k pull-down is only dynamic).
        # 100k: worst-case II 2 uA x 100k = 0.2 V < VT-(min) 0.35 V at VCCB = 1.65 V.
        # Top pin sits on the label stub (x = ux+9, between R_ser pin 2 and the label); GND directly at pin 2
        # so row 3 stays clear of the decoupling-bank rails at y_g = 101.
        sp = r_ser.pin_position("2")
        r_bpd = add_passive_v(sch, "Device:R", round(sp[0] / GRID) + 1, round(sp[1] / GRID), f"R{343+i}", "100k", "Resistor_SMD:R_0402_1005Metric")
        add_gnd(sch, r_bpd.pin_position("2"), 0)
        tp = r_bpd.pin_position("1")  # pin-on-wire T: only 2 wire ends, so finalize adds no dot by itself
        sch.add_junction(round(tp[0], 2), round(tp[1], 2), snap=False)

    # Dedicated clean decoupling bank at bottom of Block B2 (y_g = 101..106) for C308..C323 (zero overlaps!)
    add_rail(sch, "+3V3", (g(62), g(101)), 2.54)
    wire(sch, (g(62), g(101)), (g(83), g(101)))
    for i in range(8):
        add_cap_gnd(sch, 62 + i * 3, 102, f"C{308+i}", "100nF", (g(62 + i * 3), g(101)))
    add_rail(sch, "VREF_BUS", (g(90), g(101)), 2.54)
    wire(sch, (g(90), g(101)), (g(111), g(101)))
    for i in range(8):
        add_cap_gnd(sch, 90 + i * 3, 102, f"C{316+i}", "100nF", (g(90 + i * 3), g(101)))

    # ---- BLOCK B3: 4x TPD4E05U06DQA ESD + 2x12 1.27mm Connector ----
    sch.text_notes.append(("BLOCK B3: Digital ESD Array & J3 2x12 1.27mm Header", 304.80, 21.59))
    sch.text_notes.append((
        "EVT LIMITATION (review M7, decided 2026-12-01):\n"
        "J3 GPIO D0-D7 pass through SN74LXC1T45, so MCU internal\n"
        "pull-up/pull-down cannot reach the connector pins.\n"
        "EVT does NOT support GPIO pull config -> firmware must\n"
        "report it as Unsupported. Floating pins: R343-R350 100k PD.",
        304.80, 177.80,
    ))
    esd_groups = [
        ("D9",  16, ["EXT_SPI_CS0", "EXT_SPI_SCK", "EXT_SPI_MOSI", "EXT_SPI_MISO"]),
        ("D10", 30, ["EXT_UART_TXD", "EXT_UART_RXD", "EXT_PWM_OUT", "EXT_PWM_CAP"]),
        ("D11", 44, ["EXT_GPIO_D0", "EXT_GPIO_D1", "EXT_GPIO_D2", "EXT_GPIO_D3"]),
        ("D12", 58, ["EXT_GPIO_D4", "EXT_GPIO_D5", "EXT_GPIO_D6", "EXT_GPIO_D7"]),
    ]
    for dref, dy_g, nets in esd_groups:
        d_esd = sch.add_symbol(
            "Power_Protection:TPD4E05U06DQA", g(138), g(dy_g), dref, "TPD4E05U06DQA",
            footprint="Package_SON:USON-10_2.5x1.0mm_P0.5mm", snap=False,
        )
        add_gnd(sch, d_esd.pin_position("3"), 2.54)
        for pnc in ("6", "7", "9", "10"):
            sch.add_no_connect(*d_esd.pin_position(pnc))
        tie_global_left(sch, d_esd.pin_position("1"), nets[0], "bidirectional", 5.08)
        tie_global_left(sch, d_esd.pin_position("2"), nets[1], "bidirectional", 5.08)
        tie_global_right(sch, d_esd.pin_position("4"), nets[2], "bidirectional", 5.08)
        tie_global_right(sch, d_esd.pin_position("5"), nets[3], "bidirectional", 5.08)

    j3 = sch.add_symbol(
        "Connector_Generic:Conn_02x12_Odd_Even", g(138), g(83), "J3", "SHF-112-01-L-D-TH",
        footprint="usb_bustool:Samtec_SHF-112-01-L-D-TH_2x12_P1.27mm_Vertical", snap=False,   # review M5: keyed 1.27 mm box header
    )
    j3_map = {
        1: ("VREF_EXT", "rail"),      2: ("GND", "gnd"),
        3: ("I2C_EXT_SCL", "glob"),   4: ("I2C_EXT_SDA", "glob"),
        5: ("GND", "gnd"),            6: ("EXT_SPI_CS0", "glob"),
        7: ("EXT_SPI_SCK", "glob"),   8: ("EXT_SPI_MOSI", "glob"),
        9: ("EXT_SPI_MISO", "glob"), 10: ("GND", "gnd"),
        11: ("EXT_PWM_OUT", "glob"), 12: ("EXT_PWM_CAP", "glob"),
        13: ("EXT_UART_TXD", "glob"),14: ("EXT_UART_RXD", "glob"),
        15: ("GND", "gnd"),          16: ("EXT_GPIO_D0", "glob"),
        17: ("EXT_GPIO_D1", "glob"), 18: ("EXT_GPIO_D2", "glob"),
        19: ("EXT_GPIO_D3", "glob"), 20: ("EXT_GPIO_D4", "glob"),
        21: ("EXT_GPIO_D5", "glob"), 22: ("EXT_GPIO_D6", "glob"),
        23: ("EXT_GPIO_D7", "glob"), 24: ("GND", "gnd"),
    }
    for pnum, (sig, kind) in j3_map.items():
        pt = j3.pin_position(str(pnum))
        is_odd = (pnum % 2 == 1)
        if kind == "gnd":
            stub = -5.08 if is_odd else 5.08
            gx = round(pt[0] + stub, 2)
            wire(sch, pt, (gx, pt[1]))
            sch.add_power("power:GND", gx, pt[1], rotation=0, snap=False)
        elif kind == "rail":
            rx = round(pt[0] - 5.08, 2)
            wire(sch, pt, (rx, pt[1]))
            sch.add_pwr_symbol(sig, rx, pt[1], rotation=0, snap=False)
        else:
            if is_odd:
                tie_global_left(sch, pt, sig, "bidirectional", 5.08)
            else:
                tie_global_right(sch, pt, sig, "bidirectional", 5.08)

    return sch, boxes


# ==============================================================================
# PAGE 5: BLOCK C (COMPACT CAN FD) + BLOCK C-LIN (DNP PLACEHOLDER)
# ==============================================================================
def build_can_lin_sheet(parent_uuid: str) -> tuple[Schematic, list[tuple[float, float, float, float]]]:
    sch = make_sch(
        title="Block C (Non-Isolated CAN FD) & Block C-LIN (DNP Placeholder)",
        page="5",
        comment1="TCAN1044VDRBRQ1 + ACT45B + Split 120R + PESD2CAN; TJA1021xT (DNP)",
        parent_uuid=parent_uuid,
        sheet_file="04_can_lin.kicad_sch",
        pwr_start=501,  # page 4 now uses #PWR301-#PWR407 (M7 pull-downs); 401 would collide
    )
    boxes = [
        (17.78, 22.86, 254.00, 198.12),
        (264.16, 22.86, 401.32, 198.12),
        (17.78, 205.74, 401.32, 259.08),
    ]

    # ---- BLOCK C: Non-Isolated Compact CAN FD ----
    sch.text_notes.append(("BLOCK C (DNP-Trimmable): Compact 5Mbps CAN FD Transceiver + CMC + Split 120R + ESD", 20.32, 26.67))
    u21 = sch.add_symbol(
        "usb_bustool:TCAN1044VDRB", g(32), g(44), "U21", "TCAN1044VDRBRQ1",
        footprint="Package_DFN_QFN:Texas_DRB0008A", snap=False,
    )
    # Put decoupling caps BESIDE top power pins at y_top = 39 (GND at 43? Wait: U21 left pins are at y=43,44,45!)
    # So put top rail bus at y_g=33 and caps from y_top=34 -> GND at y=38 (ABOVE U21 top pins at y=40!)
    # Check: vcc21 is (32, 40), vio21 is (33, 40). Wait: U21 VCC is (31, 40) and VIO is (32, 40) -> top_y=40.
    # Bus +5V_CLEAN goes up to y_g=33, left to x=21..25 (caps C402/C403 drop 34..37 -> GND at 38, ABOVE TXD at y=43!).
    vcc21, vio21 = u21.pin_position("3"), u21.pin_position("5")
    vcc_top = (vcc21[0], g(33))
    wire(sch, vcc21, vcc_top)
    wire(sch, vcc_top, (g(21), g(33)))
    add_rail(sch, "+5V_CLEAN", vcc_top, 2.54)
    add_cap_gnd(sch, 21, 34, "C402", "1uF", (g(21), g(33)))
    add_cap_gnd(sch, 25, 34, "C403", "100nF", (g(25), g(33)))

    vio_top = (vio21[0], g(33))
    wire(sch, vio21, vio_top)
    wire(sch, vio_top, (g(39), g(33)))
    add_rail(sch, "+3V3", vio_top, 2.54)
    add_cap_gnd(sch, 39, 34, "C401", "100nF", (g(39), g(33)))

    add_gnd(sch, u21.pin_position("2"), 2.54)
    wire_ortho(sch, u21.pin_position("9"), (u21.pin_position("2")[0], u21.pin_position("2")[1] + 2.54), horiz_first=False)

    tie_global_left(sch, u21.pin_position("1"), "CAN1_TXD", "input", 7.62)
    tie_global_left(sch, u21.pin_position("4"), "CAN1_RXD", "output", 7.62)
    stb_p = u21.pin_position("8")
    tie_global_left(sch, stb_p, "CAN1_STB", "input", 7.62)
    # Place R401 horizontal BELOW STB at y_g=50, wired from (stb_p.x - 2.54, stb_p.y) down to r401.2, +3V3 on r401.1!
    r401 = add_passive_h(sch, "Device:R", 21, 50, "R401", "10k (STB PU)", "Resistor_SMD:R_0402_1005Metric")
    wire_ortho(sch, (stb_p[0] - 2.54, stb_p[1]), r401.pin_position("2"), horiz_first=False)
    add_rail(sch, "+3V3", r401.pin_position("1"), 2.54)

    # TDK ACT45B windings are 1-4 and 2-3 (datasheet circuit diagram IND0995-W), so use the
    # 1423 symbol variant and the 4-pad project footprint drawn to TDK's layout IND0996-P.
    l4 = add_passive_h_safe = sch.add_symbol(
        "Filter:Choke_CommonMode_FerriteCore_1423", g(50), g(44), "L4", "ACT45B-510-2P",
        footprint="usb_bustool:L_CommonModeChoke_TDK_ACT45B", snap=False,
    )
    wire_ortho(sch, u21.pin_position("7"), l4.pin_position("1"), horiz_first=True)
    wire_ortho(sch, u21.pin_position("6"), l4.pin_position("2"), horiz_first=True)

    canh_bus = (g(90), l4.pin_position("4")[1])
    canl_bus = (g(90), l4.pin_position("3")[1])
    wire(sch, l4.pin_position("4"), canh_bus)
    wire(sch, l4.pin_position("3"), canl_bus)
    sch.add_label("CANH_BUS", g(58), canh_bus[1], snap=False)
    sch.add_label("CANL_BUS", g(58), canl_bus[1], snap=False)

    sw4 = sch.add_symbol(
        "Switch:SW_DIP_x02", g(66), g(58), "SW4", "TERM_120R_SW",
        footprint="Button_Switch_SMD:SW_DIP_SPSTx02_Slide_Omron_A6H-2101_W6.15mm_P1.27mm", snap=False,
    )
    wire_ortho(sch, (g(60), canh_bus[1]), sw4.pin_position("1"), horiz_first=False)
    wire_ortho(sch, (g(58), canl_bus[1]), sw4.pin_position("2"), horiz_first=False)
    r402 = add_passive_v(sch, "Device:R", 74, 58, "R402", "60.4R 1% 0805", "Resistor_SMD:R_0805_2012Metric")
    r403 = add_passive_v(sch, "Device:R", 74, 65, "R403", "60.4R 1% 0805", "Resistor_SMD:R_0805_2012Metric")
    wire_ortho(sch, sw4.pin_position("4"), r402.pin_position("1"), horiz_first=True)
    wire(sch, r402.pin_position("2"), r403.pin_position("1"))
    # SW4.3 -> R403.2 goes down the free x=71 column; going via x=74 ran over all four
    # R402/R403 pins and shorted CANH to CANL through SW4.
    term_jog = g(71)
    wire(sch, sw4.pin_position("3"), (term_jog, sw4.pin_position("3")[1]))
    wire(sch, (term_jog, sw4.pin_position("3")[1]), (term_jog, r403.pin_position("2")[1]))
    wire(sch, (term_jog, r403.pin_position("2")[1]), r403.pin_position("2"))
    add_cap_gnd(sch, 78, 63, "C404", "4.7nF 100V", r402.pin_position("2"), "Capacitor_SMD:C_0603_1608Metric")

    d13 = sch.add_symbol(
        "usb_bustool:PESD2CAN", g(82), g(52), "D13", "PESD2CAN",
        footprint="Package_TO_SOT_SMD:SOT-23", snap=False,
    )
    wire_ortho(sch, (g(74), canh_bus[1]), d13.pin_position("1"), horiz_first=False)
    wire_ortho(sch, (g(76), canl_bus[1]), d13.pin_position("2"), horiz_first=False)
    add_gnd(sch, d13.pin_position("3"), 2.54)

    j4 = sch.add_symbol(
        "Connector_Generic:Conn_01x03", g(93), g(45), "J4", "CAN 3.81mm 3P",
        footprint="TerminalBlock_Phoenix:TerminalBlock_Phoenix_MKDS-1-3-3.81_1x03_P3.81mm_Horizontal", snap=False,
    )
    wire_ortho(sch, canh_bus, j4.pin_position("1"), horiz_first=True)
    wire_ortho(sch, canl_bus, j4.pin_position("2"), horiz_first=True)
    add_gnd(sch, j4.pin_position("3"), 5.08)

    # ---- BLOCK C-LIN: DNP Placeholder on UART2 (PB26/PB27) ----
    sch.text_notes.append(("BLOCK C-LIN (ALL COMPONENTS MARKED DNP ON EVT)", 266.70, 26.67))
    u22 = sch.add_symbol(
        "Interface_CAN_LIN:TJA1021xT", g(126), g(44), "U22", "TJA1021xT (DNP)",
        footprint="Package_SO:SOIC-8_3.9x4.9mm_P1.27mm", dnp=True, in_bom=False, snap=False,
    )
    tie_global_left(sch, u22.pin_position("1"), "LIN_RXD", "output", 7.62)
    tie_global_left(sch, u22.pin_position("4"), "LIN_TXD", "input", 7.62)
    r404 = add_passive_v(sch, "Device:R", 119, 34, "R404", "10k (DNP)", "Resistor_SMD:R_0402_1005Metric", dnp=True)
    add_rail(sch, "+3V3", r404.pin_position("1"), 2.54)
    wire_ortho(sch, (u22.pin_position("1")[0] - 5.08, u22.pin_position("1")[1]), r404.pin_position("2"), horiz_first=False)

    r405 = add_passive_v(sch, "Device:R", 114, 48, "R405", "10k (DNP)", "Resistor_SMD:R_0402_1005Metric", dnp=True)
    add_rail(sch, "+3V3", r405.pin_position("1"), 2.54)
    # SLP_N leaves sideways to the free x=116 column; dropping straight down x=121 ran over
    # WAKE_N (pin 3) and merged the two pins.
    slp_p = u22.pin_position("2")
    wire(sch, slp_p, (g(116), slp_p[1]))
    wire_ortho(sch, (g(116), slp_p[1]), r405.pin_position("2"), horiz_first=False)
    r406 = add_passive_v(sch, "Device:R", 118, 50, "R406", "10k (DNP)", "Resistor_SMD:R_0402_1005Metric", dnp=True)
    wire_ortho(sch, u22.pin_position("3"), r406.pin_position("1"), horiz_first=True)
    add_gnd(sch, r406.pin_position("2"), 2.54)
    sch.add_no_connect(*u22.pin_position("8"))
    add_gnd(sch, u22.pin_position("5"), 2.54)

    vbat22 = u22.pin_position("7")
    vbat22_top = (vbat22[0], g(33))
    wire(sch, vbat22, vbat22_top)
    wire(sch, vbat22_top, (g(131), g(33)))
    add_rail(sch, "VBAT_LIN", vbat22_top, 2.54)
    add_cap_gnd(sch, 131, 34, "C405", "100nF (DNP)", (g(131), g(33)), dnp=True)

    # rotation=90 puts the anode (pin 2) on top at the VBAT_LIN rail and the cathode (pin 1) at the
    # bottom facing R407; with 270 the K->R407 wire ran back over the anode and shorted D14.
    d14 = add_passive_v(sch, "Device:D_Schottky", 138, 37, "D14", "BAT54 (DNP)", "Diode_SMD:D_SOD-323", rotation=90, dnp=True, in_bom=False)
    r407 = add_passive_v(sch, "Device:R", 138, 41, "R407", "1k (DNP)", "Resistor_SMD:R_0402_1005Metric", dnp=True)
    add_rail(sch, "VBAT_LIN", d14.pin_position("2"), 2.54)
    wire(sch, d14.pin_position("1"), r407.pin_position("1"))
    wire_ortho(sch, u22.pin_position("6"), r407.pin_position("2"), horiz_first=True)
    add_cap_gnd(sch, 143, 49, "C406", "220pF (DNP)", u22.pin_position("6"), dnp=True)

    j5 = sch.add_symbol(
        "Connector_Generic:Conn_01x03", g(150), g(45), "J5", "LIN 3P (DNP)",
        footprint="Connector_JST:JST_XH_B3B-XH-A_1x03_P2.50mm_Vertical", dnp=True, in_bom=False, snap=False,
    )
    wire_ortho(sch, u22.pin_position("6"), j5.pin_position("1"), horiz_first=False)
    vbat_p = j5.pin_position("2")
    wire(sch, vbat_p, (vbat_p[0] + 5.08, vbat_p[1]))
    add_rail(sch, "VBAT_LIN", (vbat_p[0] + 5.08, vbat_p[1]), 0.0)
    add_pwr_flag(sch, (vbat_p[0] + 5.08, vbat_p[1]), 2.54, 0.0)
    add_gnd(sch, j5.pin_position("3"), 5.08)

    sch.text_notes.append((
        "CAN FD & LIN DESIGN NOTES:\n"
        "- TCAN1044VDRBRQ1 (VSON-8 3x3mm) shares the exact footprint/pinout of NXP TJA1042TK/3\n"
        "  and TJA1044GT/3 as drop-in second sources.\n"
        "- STB (Pin 8) has a 10k pull-up to +3V3 so the transceiver powers up silently in Standby\n"
        "  until firmware pulls PB18 LOW.\n"
        "- SW4 enables/disables BOTH halves of the Split 120R termination symmetrically;\n"
        "  R402/R403 use 0805 for surge withstand.\n"
        "- Block C-LIN is reserved on UART2 (PB26/PB27) for future LIN transceiver population\n"
        "  with external 12V VBAT_LIN.",
        22.86, 216.92,
    ))

    build_j2_vref_out_protection(sch, boxes)
    return sch, boxes


def build_j2_vref_out_protection(sch: Schematic, boxes: list) -> None:
    """Block A3 (review N1, user-approved 2026-12-01): J2.1 VREF output, ~100 mA, output-only.

    VREF_BUS -> R408 0.68R -> Q4 (inner) | VJ_S | Q5 (outer) -> VJ_P -> F4 PTC -> D17 TVS -> VREF_J2 (J2.1 on
    page 4). Gate VJ_G is held at VJ_S by R409 (FETs OFF by default, fail-safe when unpowered); Q7 (NPN) pulls
    VJ_G to GND = ON unless a fault is flagged. U24 TLV9032 on +3V3 (independent of SW1 and of the fault) flags
    (A) J2 side above VREF_BUS by ~30-55 mV (blocks back-feed and any over-voltage) and (B) J2 side below
    ~-0.15 V (reverse). Either output high (resistor-OR into FLT_B) turns Q6 on -> PNP Q8 shorts VJ_G to VJ_S
    (fast OFF) -- and Q9, which pulls Q7's base (Q7_B) low. Q7 needs ~1.9-2.5 V on +3V3 (R424 B-E divider) and
    ~1 ms (C407) before it can turn on, so a comparator still below its 1.65 V minimum / 20 us power-on time
    cannot read as "OK". No bulk capacitor on VREF_BUS: extra capacitance there would make SW1's 5 V -> 3.3 V
    break-before-make charge dump into +3V3 exceed the HPM6360's 3.6 V limit (review N2). Report 11.8.
    """
    # Placed on page 5 for space (page 4 Block A is full); J2 itself is on page 4, joined by VREF_J2.
    boxes[-1] = (17.78, 205.74, 170.18, 259.08)          # existing notes box, narrowed
    boxes.append((172.72, 205.74, 401.32, 248.92))
    sch.text_notes.append(("A3. J2.1 VREF output protection (~100 mA, output-only, +15 V / -12 V) - J2 is on page 4", 175.26, 207.01))
    R0402 = "Resistor_SMD:R_0402_1005Metric"
    SOT23 = "Package_TO_SOT_SMD:SOT-23"

    # ---- main path (y = 86) ----
    vb = (g(70), g(86))
    add_rail(sch, "VREF_BUS", vb, 2.54)
    wire(sch, vb, (g(76), g(86)))
    r415 = add_passive_h(sch, "Device:R", 76, 86, "R408", "0.68R 1%", "Resistor_SMD:R_0603_1608Metric")
    q8 = sch.add_symbol("Transistor_FET:DMG2301L", g(83), g(87), "Q4", "DMG2305UX-7", footprint=SOT23, rotation=90, snap=False)
    q9 = sch.add_symbol("Transistor_FET:DMG2301L", g(91), g(87), "Q5", "DMG2305UX-7", footprint=SOT23, rotation=90, snap=False)
    q9.mirror = "y"
    wire(sch, r415.pin_position("2"), q8.pin_position("3"))         # R408 -> Q4 drain
    wire(sch, q8.pin_position("2"), q9.pin_position("2"))           # common source VJ_S
    gy = g(91)
    wire(sch, q8.pin_position("1"), (q8.pin_position("1")[0], gy))
    wire(sch, q9.pin_position("1"), (q9.pin_position("1")[0], gy))
    wire(sch, (q8.pin_position("1")[0], gy), (g(94), gy))           # common gate VJ_G
    sch.add_label("VJ_G", g(94), gy, snap=False)
    d18 = add_passive_v(sch, "Device:D_Zener", 86, 86, "D18", "MM3Z6V8ST1G", "Diode_SMD:D_SOD-323", rotation=270)
    wire(sch, d18.pin_position("2"), (g(86), gy))                   # K on VJ_S, A on VJ_G
    r416 = add_passive_v(sch, "Device:R", 88, 86, "R409", "100k", R0402)
    wire(sch, r416.pin_position("2"), (g(88), gy))                  # gate held at source = OFF
    wire(sch, (g(87), g(86)), (g(87), g(84)))
    sch.add_label("VJ_S", g(87), g(84), snap=False)
    jp = (g(94), g(86))
    wire(sch, q9.pin_position("3"), (g(95), g(86)))                 # Q5 drain -> VJ_P -> F4
    wire(sch, jp, (g(94), g(84)))
    sch.add_label("VJ_P", g(94), g(84), snap=False)
    f4 = add_passive_h(sch, "Device:Polyfuse", 95, 86, "F4", "MF-NSMF035/30X-2", "Fuse:Fuse_1206_3216Metric")
    d17 = add_passive_v(sch, "Device:D_TVS", 100, 86, "D17", "TSD15CDYFR", "Diode_SMD:D_SOD-323", rotation=90)
    d17_bot = max((d17.pin_position("1"), d17.pin_position("2")), key=lambda p: p[1])
    add_gnd(sch, d17_bot, 2.54)
    vout = (g(102), g(86))
    wire(sch, f4.pin_position("2"), vout)
    add_rail(sch, "VREF_J2", vout, 2.54)
    add_pwr_flag(sch, (g(103), g(86)), 0, -2.54)
    wire(sch, vout, (g(103), g(86)))

    # ---- gate driver ----
    qp = sch.add_symbol("Transistor_BJT:MMBT3906", g(108), g(88), "Q8", "MMBT3906", footprint=SOT23, rotation=180, snap=False)
    wire(sch, qp.pin_position("2"), (qp.pin_position("2")[0], g(85)))     # emitter -> VJ_S
    sch.add_label("VJ_S", qp.pin_position("2")[0], g(85), snap=False)
    wire(sch, qp.pin_position("3"), (qp.pin_position("3")[0], g(92)))     # collector -> VJ_G
    sch.add_label("VJ_G", qp.pin_position("3")[0], g(92), snap=False)
    pb = qp.pin_position("1")
    wire(sch, pb, (g(112), pb[1]))
    r410 = add_passive_v(sch, "Device:R", 112, 85, "R410", "47k", R0402)   # Q8 base to emitter (OFF)
    wire(sch, r410.pin_position("1"), (g(112), g(84)))
    sch.add_label("VJ_S", g(112), g(84), snap=False)
    r411 = add_passive_h(sch, "Device:R", 113, 88, "R411", "2.2k", "Resistor_SMD:R_0603_1608Metric")  # Q8 base drive (0603: ~92 mW at +15 V)
    wire(sch, (g(112), pb[1]), r411.pin_position("1"))
    q6 = sch.add_symbol("Transistor_BJT:MMBT3904", g(117), g(90), "Q6", "MMBT3904", footprint=SOT23, snap=False)
    wire(sch, r411.pin_position("2"), q6.pin_position("3"))
    add_gnd(sch, q6.pin_position("2"), 2.54)
    fb = q6.pin_position("1")                                              # FLT_B
    r412 = add_passive_v(sch, "Device:R", 113, 91, "R412", "10k", R0402)   # resistor-OR of the two outputs
    wire(sch, r412.pin_position("1"), (g(113), fb[1]))
    wire(sch, (g(113), fb[1]), fb)
    wire(sch, r412.pin_position("2"), (g(113), g(95)))
    sch.add_label("CMP_REV", g(113), g(95), snap=False)
    r413 = add_passive_v(sch, "Device:R", 111, 91, "R413", "10k", R0402)
    wire(sch, r413.pin_position("1"), (g(111), fb[1]))
    wire(sch, (g(111), fb[1]), (g(113), fb[1]))
    wire(sch, r413.pin_position("2"), (g(111), g(96)))
    sch.add_label("CMP_NEG", g(111), g(96), snap=False)
    sch.add_label("FLT_B", g(111), fb[1], snap=False)
    q7 = sch.add_symbol("Transistor_BJT:MMBT3904", g(122), g(92), "Q7", "MMBT3904", footprint=SOT23, snap=False)
    add_gnd(sch, q7.pin_position("2"), 2.54)
    r414 = add_passive_v(sch, "Device:R", 123, 86, "R414", "1k", R0402)    # Q7 collector -> VJ_G
    wire(sch, r414.pin_position("2"), q7.pin_position("3"))
    wire(sch, r414.pin_position("1"), (g(123), g(85)))
    sch.add_label("VJ_G", g(123), g(85), snap=False)
    r415b = add_passive_v(sch, "Device:R", 120, 87, "R415", "47k", R0402)  # Q7 base pull-up to +3V3
    add_rail(sch, "+3V3", r415b.pin_position("1"), 2.54)
    wire(sch, r415b.pin_position("2"), q7.pin_position("1"))
    sch.add_label("Q7_B", g(120), g(91), snap=False)
    # Q9 (base on FLT_B) pulls Q7_B low on a fault; R424 / C407 set Q7's turn-on threshold and delay.
    q9 = sch.add_symbol("Transistor_BJT:MMBT3904", g(78), g(95), "Q9", "MMBT3904", footprint=SOT23, rotation=270, snap=False)
    wire(sch, q9.pin_position("1"), (q9.pin_position("1")[0], g(92)))
    sch.add_label("FLT_B", q9.pin_position("1")[0], g(92), snap=False)
    add_gnd(sch, q9.pin_position("2"), 1.27)
    tie_local_right(sch, q9.pin_position("3"), "Q7_B", 2.54)
    r424 = add_passive_v(sch, "Device:R", 96, 93, "R424", "15k", R0402)
    wire(sch, r424.pin_position("1"), (g(96), g(92)))
    sch.add_label("Q7_B", g(96), g(92), snap=False)
    add_gnd(sch, r424.pin_position("2"), 1.27)
    c407 = add_passive_v(sch, "Device:C", 99, 93, "C407", "100nF", "Capacitor_SMD:C_0402_1005Metric")
    wire(sch, c407.pin_position("1"), (g(99), g(92)))
    sch.add_label("Q7_B", g(99), g(92), snap=False)
    add_gnd(sch, c407.pin_position("2"), 1.27)

    # ---- comparator U24 (TLV9032, +3V3) and sense networks ----
    ua = sch.add_symbol("Comparator:LMV393", g(145), g(87), "U24", "TLV9032DDFR", footprint="Package_TO_SOT_SMD:SOT-23-8", unit=1, snap=False)
    ub = sch.add_symbol("Comparator:LMV393", g(145), g(94), "U24", "TLV9032DDFR", footprint="Package_TO_SOT_SMD:SOT-23-8", unit=2, snap=False)
    ub.mirror = "x"                                                       # IN+ (GND) at the bottom
    uc = sch.add_symbol("Comparator:LMV393", g(155), g(90), "U24", "TLV9032DDFR", footprint="Package_TO_SOT_SMD:SOT-23-8", unit=3, snap=False)
    tie_local_right(sch, ua.pin_position("1"), "CMP_REV", 2.54)
    tie_local_right(sch, ub.pin_position("7"), "CMP_NEG", 2.54)
    v_plus = uc.pin_position("8")
    add_rail(sch, "+3V3", v_plus, 2.54)
    add_gnd(sch, uc.pin_position("4"), 2.54)
    add_cap_gnd(sch, 157, 87, "C409", "100nF", (v_plus[0], v_plus[1] - 2.54))
    tie_local_left(sch, ua.pin_position("3"), "J_INA", 7.62)              # + : J side / 3
    tie_local_left(sch, ua.pin_position("2"), "J_INC", 7.62)              # - : VREF_BUS / 3 + offset
    add_gnd(sch, ub.pin_position("5"), 2.54)                              # + : GND
    tie_local_left(sch, ub.pin_position("6"), "J_INB", 7.62)              # - : reverse-detect node

    def divider(x_g: int, top_net: str, top_is_rail: bool, ref_hi: str, val_hi: str, ref_lo: str, val_lo: str, mid: str):
        rh = add_passive_v(sch, "Device:R", x_g, 83, ref_hi, val_hi, R0402)
        rl = add_passive_v(sch, "Device:R", x_g, 87, ref_lo, val_lo, R0402)
        if top_is_rail:
            add_rail(sch, top_net, rh.pin_position("1"), 2.54)
        else:
            wire(sch, rh.pin_position("1"), (g(x_g), g(82)))
            sch.add_label(top_net, g(x_g), g(82), snap=False)
        wire(sch, rh.pin_position("2"), rl.pin_position("1"))
        add_gnd(sch, rl.pin_position("2"), 2.54)
        tie_local_right(sch, (g(x_g), g(86)), mid, 2.54)

    def offset(x_g: int, ref: str, val: str, mid: str):
        r = add_passive_v(sch, "Device:R", x_g, 92, ref, val, R0402)
        add_rail(sch, "+3V3", r.pin_position("1"), 2.54)
        tie_local_right(sch, r.pin_position("2"), mid, 2.54)

    divider(127, "VJ_P", False, "R416", "200k 0.1%", "R417", "100k 0.1%", "J_INA")
    divider(131, "VREF_BUS", True, "R418", "200k 0.1%", "R419", "100k 0.1%", "J_INC")
    offset(129, "R420", "10M", "J_INC")                                  # +3V3 -> J_INC: offset = (9.9 V - VREF_BUS) x 6.7 mV/V at J2
    divider(135, "VJ_P", False, "R421", "200k", "R422", "100k", "J_INB")
    offset(133, "R423", "4.42M", "J_INB")                                # +3V3 -> J_INB: sets -0.15 V

def write_readme(sch_dir: Path) -> None:
    content = """# USB_BUSTOOL EVT v1.2 KiCad 10 原理图工程

本目录存放 **多功能 USB 总线工具（HPM6360）EVT v1.2 紧凑全功能版** 的完整 KiCad 10 层次原理图工程。

## 目录结构

- `usb_bustool_evt.kicad_pro`：KiCad 10 工程配置（4 层板、嘉立创 `0.127 mm` 默认线宽/间距与过孔规则）。
- `usb_bustool_evt.kicad_sch`：**第 1 页（顶层总图）**，包含 4 张子页框、供电链路摘要与 DNP 裁剪矩阵。
- `01_power_usb.kicad_sch`：**第 2 页**，USB Type-C、`TPD2E2U06DRL`、`0603 500 mA` 保险丝 + `PESD5V0S1BA`、`SY6280AAC` 限流防倒灌开关、`SY8089AAAC` 3.3 V 主降压与星型磁珠分支、`ME6211C18M5G` 1.8 V LDO、`TPS61023DRL` 5.0 V 同步升压、`TPS2553DBV ×2`、四档 `VREF` 开关 `SW1` 及双路 ADC 电压检测分压。
- `02_mcu_core.kicad_sch`：**第 3 页**，`HPM6360IPA`（`U7A/U7B/U7C` 三单元）、`W25Q128JVPIQ`（`XPI0 PA00–PA05`）、`24 MHz` 晶振、片上 DCDC `4.7 µH -> 1.2 V`、`VDD_PMCCAP/VDD_OTPCAP` 独立去耦、`BOOT0/BOOT1`、`PZ01 RESETN`、`PZ02 BOOT_KEY`、JTAG/UART0 测试焊盘与 4 颗状态 LED。
- `03_i2c_digital_fe.kicad_sch`：**第 4 页**，Block A（`PCA9617ADP` + `TMUX1112RSV` 高电平可切上拉 + `PESD5V0S1UL` + `JST-GH 4P`）与 Block B（`TXU0304BQA` + `TXU0204BQA` + `SN74LXC1T45DCK ×8` + `TPD4E05U06DQA ×4` + `2×12 1.27 mm` 防呆牛角座）。
- `04_can_lin.kicad_sch`：**第 5 页**，Block C（`TCAN1044VDRBRQ1` + `ACT45B-510-2P` + 可切 Split 120 Ω + `PESD2CAN` + `3.81 mm 3P` 端子）与 Block C-LIN（`TJA1021xT` DNP 占位）。
- `sym-lib-table` & `lib/usb_bustool.kicad_sym`：项目本地定制芯片库（严格按官方数据手册核对引脚编号与电气类型）。
- `fp-lib-table` & `lib/usb_bustool.pretty/`：项目本地封装库（目前只有 `L_CommonModeChoke_TDK_ACT45B`，按 TDK ACT45B 手册推荐焊盘绘制；手写静态文件，不由脚本生成）。
- `generate_schematic.py` & `build_lib.py`：可重复执行脚本，用于一键重新生成符号库与全部 5 页原理图。
- `exports/`：KiCad 10 CLI 导出的 5 页 PDF（`usb_bustool_evt-schematic.pdf`）、全量 ERC 报告（`erc.json`）与 BOM（`bom.csv`）。

## 用 KiCad 打开与重新生成

1. 直接用 KiCad 10 打开 `sch/usb_bustool_evt.kicad_pro`。
2. 如需通过脚本修改并重新生成全部原理图及导出件：

```sh
~/.local/share/uv/tools/kicad-tools/bin/python sch/generate_schematic.py
/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli sch erc --severity-all --format json --output sch/exports/erc.json sch/usb_bustool_evt.kicad_sch
/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli sch export pdf --output sch/exports/usb_bustool_evt-schematic.pdf sch/usb_bustool_evt.kicad_sch
/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli sch export bom --output sch/exports/bom.csv sch/usb_bustool_evt.kicad_sch
```
"""
    (sch_dir / "README.md").write_text(content, encoding="utf-8")


def main() -> None:
    assert len(HPM6360_ALL_PINS) == 145
    generate_library(LOCAL_LIB)
    generate_project(SCH_DIR / f"{PROJECT_NAME}.kicad_pro")
    (SCH_DIR / "exports").mkdir(parents=True, exist_ok=True)

    root_probe = make_sch(
        title="USB_BUSTOOL EVT v1.2 — Top-Level Architecture & Hierarchy",
        page="1",
        comment1="Top-Level Hierarchical Schematic (4 Sub-Sheets, 5 Pages Total)",
        pwr_start=1,
    )
    root_uuid = root_probe.sheet_uuid

    p2, boxes2 = build_power_usb_sheet(root_uuid)
    p3, boxes3 = build_mcu_core_sheet(root_uuid)
    p4, boxes4 = build_i2c_digital_fe_sheet(root_uuid)
    p5, boxes5 = build_can_lin_sheet(root_uuid)

    child_specs = [
        {"name": "01_Power_USB", "file": "01_power_usb.kicad_sch", "uuid": p2.sheet_uuid, "x": 30.48, "y": 58.42, "w": 175.26, "h": 53.34},
        {"name": "02_MCU_Core", "file": "02_mcu_core.kicad_sch", "uuid": p3.sheet_uuid, "x": 215.90, "y": 58.42, "w": 175.26, "h": 53.34},
        {"name": "03_I2C_Digital_FE", "file": "03_i2c_digital_fe.kicad_sch", "uuid": p4.sheet_uuid, "x": 30.48, "y": 119.38, "w": 175.26, "h": 53.34},
        {"name": "04_CAN_LIN", "file": "04_can_lin.kicad_sch", "uuid": p5.sheet_uuid, "x": 215.90, "y": 119.38, "w": 175.26, "h": 53.34},
    ]

    p1, boxes1 = build_root_sheet(child_specs)
    assert p1.sheet_uuid == root_uuid

    all_instances = [
        ("/", "1"),
        (p2.sheet_path, "2"),
        (p3.sheet_path, "3"),
        (p4.sheet_path, "4"),
        (p5.sheet_path, "5"),
    ]
    inject_extras_and_write(p1, SCH_DIR / f"{PROJECT_NAME}.kicad_sch", boxes=boxes1, sheets=child_specs, all_sheet_instances=all_instances, label="Page1")
    inject_extras_and_write(p2, SCH_DIR / "01_power_usb.kicad_sch", boxes=boxes2, label="Page2")
    inject_extras_and_write(p3, SCH_DIR / "02_mcu_core.kicad_sch", boxes=boxes3, label="Page3")
    inject_extras_and_write(p4, SCH_DIR / "03_i2c_digital_fe.kicad_sch", boxes=boxes4, label="Page4")
    inject_extras_and_write(p5, SCH_DIR / "04_can_lin.kicad_sch", boxes=boxes5, label="Page5")

    for label, s in [("Page1", p1), ("Page2", p2), ("Page3", p3), ("Page4", p4), ("Page5", p5)]:
        issues = s.validate()
        errs = [i for i in issues if i.get("severity") == "error"]
        print(f"{label} validate(): {len(issues)} issues ({len(errs)} errors), {len(s.wires)} wires, {len(s.junctions)} junctions")

    write_readme(SCH_DIR)
    print("Generated all 5 schematic pages and README.md successfully.")


if __name__ == "__main__":
    main()
