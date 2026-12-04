#!/usr/bin/env python3
"""Build the EVT v1.2 PCB (placement only, no tracks) from the schematic netlist.

Run with KiCad's bundled Python, which ships the pcbnew module:

  /Applications/KiCad/KiCad.app/Contents/Frameworks/Python.framework/Versions/3.9/bin/python3 sch/build_pcb.py

Board decisions (review report docs/hardware/evt-schematic-review-2026-11-30.md, 11.12):
  - JLC04161H-3313 4-layer, 1.6 mm (layer data still to confirm in the JLC impedance calculator)
  - 100 x 60 mm (user decision 2026-12-01, report 11.16; was 60 x 40 mm), 4x M2 holes in the corners.
    The anchor table below is the 60 x 40 layout; anchors are stretched to the new outline (parts inside U7's
    pad ring keep their offset from U7), edge connectors stay flush with their edges, pulls stay relative.
  - connector layout A: J1 left edge; J3 right edge; SW1 + J2 top edge (right); J4 + J5 bottom edge (right);
    SW4 (CAN termination DIP) moved off the edge into the CAN chain (report 11.14)
  - U7 rotated 180 deg so USB0 (pins 91-93) faces J1; U8 Flash then sits right of U7

Connectors, holes and U7 are placed at fixed positions. ICs get an anchor point; a few parts are "pulled" so
named pads sit next to pads already placed (buck LX loop, CAN chain J4 -> D13 -> SW4 -> L4 -> U21); every other part is put
next to the pad it connects to (its "owner" is the connected IC nearest to it on the schematic) by a
nearest-free-spot search on courtyard rectangles. Output: sch/usb_bustool_evt.kicad_pcb.
The script refuses to overwrite a board that already has tracks, vias or zones unless run with --force.
After sch/generate_schematic.py (which rewrites .kicad_pro without net classes), restore them with
  ... sch/build_pcb.py --net-classes-only     (writes .kicad_pro net classes + sch/net_class_map.json only)
Coordinates in the tables are board-relative mm: origin = top-left board corner, x right, y down.
"""
import collections
import math
import os
import re
import subprocess
import tempfile
import xml.etree.ElementTree as ET

import pcbnew

HERE = os.path.dirname(os.path.abspath(__file__))
KICAD_CLI = "/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli"
SYS_FP = "/Applications/KiCad/KiCad.app/Contents/SharedSupport/footprints"
PROJ_LIBS = {"usb_bustool": os.path.join(HERE, "lib", "usb_bustool.pretty")}
ROOT_SCH = os.path.join(HERE, "usb_bustool_evt.kicad_sch")
OUT_PCB = os.path.join(HERE, "usb_bustool_evt.kicad_pcb")

OX, OY = 100.0, 100.0      # board top-left corner in KiCad coordinates (mm)
BASE_W, BASE_H = 60.0, 40.0   # outline the ANCHOR table was laid out on
W, H = 100.0, 60.0
SX, SY = W / BASE_W, H / BASE_H
EDGE_MARGIN = 0.25         # courtyard keep-in from the board edge for auto-placed parts
U7_HALO = 1.5             # top-side fan-out ring around U7 kept free of auto-placed parts
U7_CAP_INSET = 2.6        # bottom-side U7 decoupling: cap centre this far inside its pad (leaves a via ring)

# ---- fixed placements: ref -> (x, y, rotation_deg, side) -------------------------------------------
U7_BASE = (25.0, 19.6)            # U7 centre on the 60 x 40 layout
FIXED = {
    "H1": (3.0, 3.0, 0, "F"), "H2": (W - 3.0, 3.0, 0, "F"), "H3": (3.0, H - 3.0, 0, "F"), "H4": (W - 3.0, H - 3.0, 0, "F"),
    "J1": (4.22, H / 2, 270, "F"),                       # mouth (footprint +y) flush with the left edge
    "U7": (U7_BASE[0] * SX, U7_BASE[1] * SY, 180, "F"),  # USB0 pins 91-93 on the left side, level with J1
    "SW1": (42.0 * SX, 2.5, 180, "F"),                   # lever row (footprint +y) at the top edge
    "J2": (49.7 * SX, 3.25, 180, "F"),                   # mating face (footprint +y) at the top edge
    "J3": (W - 3.73, H / 2 - 6.98, 0, "F"),              # pin 1 at the top, flush with the right edge, centred
    "J4": (43.94 * SX, H - 4.16, 0, "F"),                # wire entry toward the bottom edge (checked in 3D)
    "J5": (24.5 * SX, H - 3.94, 0, "F"),
}

# ---- anchored parts: ref -> (x, y, rotations_to_try, side); nearest free spot to (x, y) --------------
ANCHOR = {
    # top: USB entry, buck / boost / LDO, clocks, Flash, 1.2 V inductor, CAN chain, A2 input protection, LEDs
    "U1": (8.0, 9.5, (0, 90), "F"),
    "U2": (11.5, 3.2, (0, 90), "F"),
    "U4": (20.5, 3.0, (0, 90), "F"),
    "U3": (10.0, 36.0, (0, 90), "F"),
    "D1": (11.0, 22.6, (0, 90), "F"),
    "L3": (39.5, 11.0, (0, 90), "F"), "U8": (42.0, 18.0, (90, 0), "F"),
    "Q1": (46.5, 10.0, (0, 90), "F"), "Q2": (50.5, 10.0, (0, 90), "F"),
    "Q3": (46.5, 14.0, (0, 90), "F"), "U23": (50.5, 14.0, (0, 90), "F"),
    "D3": (2.2, 27.5, (0,), "F"), "D4": (2.2, 29.3, (0,), "F"), "D5": (2.2, 31.1, (0,), "F"), "D6": (2.2, 32.9, (0,), "F"),
    # bottom: VREF current limit / back-feed switches next to SW1, level shifters + ESD next to J3,
    # A3 J2.1 protection, debug keys, LIN (DNP), crystals
    "U25": (13.5, 2.8, (0, 90), "B"), "U26": (17.0, 2.8, (0, 90), "B"), "U5": (21.0, 3.0, (0, 90), "B"),
    "U6": (25.0, 3.0, (0, 90), "B"), "U27": (29.0, 2.8, (0, 90), "B"),
    "U9": (45.0, 12.5, (0, 90), "B"), "U10": (41.0, 12.5, (0, 90), "B"),
    "U11": (50.5, 16.8, (0, 90), "B"), "U12": (50.5, 20.5, (0, 90), "B"),
    "D9": (53.8, 16.8, (90,), "B"), "D10": (53.8, 20.5, (90,), "B"),
    "D11": (53.8, 23.8, (90,), "B"), "D12": (53.8, 26.8, (90,), "B"),
    # 8x SN74LXC1T45: bottom, under U7's inner area (between the EP via field and the decoupling ring)
    "U13": (19.5, 13.0, (0, 90), "B"), "U14": (19.5, 16.0, (0, 90), "B"),
    "U15": (19.5, 23.5, (0, 90), "B"), "U16": (19.5, 26.5, (0, 90), "B"),
    "U17": (30.5, 13.0, (0, 90), "B"), "U18": (30.5, 16.0, (0, 90), "B"),
    "U19": (30.5, 23.5, (0, 90), "B"), "U20": (30.5, 26.5, (0, 90), "B"),
    # A3 (J2.1 output protection): bottom, lower right under the CAN chain (VREF_J2 runs up to J2 pin 1)
    "U24": (48.5, 27.0, (0, 90), "B"),
    "Q4": (40.0, 22.0, (0, 90), "B"), "Q5": (44.0, 22.0, (0, 90), "B"),
    "Q8": (40.0, 26.0, (0, 90), "B"), "Q6": (44.0, 26.0, (0, 90), "B"),
    "Q7": (40.0, 30.0, (0, 90), "B"), "Q9": (44.0, 30.0, (0, 90), "B"),
    "U22": (34.5, 36.5, (0, 90), "B"),
    "SW2": (6.8, 9.5, (0,), "B"), "SW3": (6.8, 30.0, (0,), "B"),
    "Y2": (30.0, 10.5, (0, 90), "B"),
    "Y1": (17.6, 18.0, (0, 90), "B"),      # under U7, inside the left pad row, next to XTAL pins 88/89
    "FB1": (17.0, 15.8, (0, 90), "B"),     # +3V3 -> +3V3_ANA bead, inside the ring near analog pins 85/87
}
ANCHOR_FIRST = ("U8", "L3")    # placed before the pulled CAN chain so the Flash stays next to XPI0 pins 21-27

# stretch the 60 x 40 anchors to the outline, except parts that belong next to a fixed part: those keep
# their 60 x 40 offset from it (U7 ring / Flash / 1.2 V inductor, USB entry at J1, J3 front end and A2)
RELATIVE_TO = {
    "U7": (U7_BASE, {"U13", "U14", "U15", "U16", "U17", "U18", "U19", "U20", "Y1", "Y2", "FB1", "U8", "L3"}),
    "J1": ((4.22, 20.0), {"D1", "U1"}),
    "J3": ((56.27, 13.02), {"D9", "D10", "D11", "D12", "U9", "U10", "U11", "U12", "Q1", "Q2", "Q3", "U23"}),
}


def _stretch(ref, x, y):
    for anchor_ref, (base, members) in RELATIVE_TO.items():
        if ref in members:
            return FIXED[anchor_ref][0] + x - base[0], FIXED[anchor_ref][1] + y - base[1]
    return x * SX, y * SY


ANCHOR = {r: _stretch(r, v[0], v[1]) + tuple(v[2:]) for r, v in ANCHOR.items()}

# debug / test pads: two rows on the bottom, under the lower-left board area (group moves, 2.54 mm pitch stays)
TP_ORDER = ["TP4", "TP5", "TP6", "TP7", "TP8", "TP3", "TP9", "TP1", "TP2", "TP10", "TP11", "TP12", "TP13"]
for _i, _tp in enumerate(TP_ORDER):
    ANCHOR[_tp] = (6.8 * SX + (_i % 7) * 2.54, 34.0 * SY + (_i // 7) * 2.54, (0,), "B")    # 2.54 mm probe grid

# ---- pulled parts: placed (rotation + spot) so the listed pads land as close as possible to pads of parts
# already placed; ref -> (side, [(my_pad, other_ref, other_pad), ...]); processed in order after ANCHOR.
PULL = collections.OrderedDict([
    ("L1", ("F", [("1", "U2", "3")])),                       # buck: L1 pad 1 right at SY8089 LX (pin 3)
    ("C106", ("F", [("1", "U2", "4")])),                     # buck input 10 uF at VIN
    ("C108", ("F", [("1", "L1", "2")])),                     # buck output 2x 22 uF at L1 pad 2
    ("C109", ("F", [("1", "L1", "2")])),
    ("C110", ("F", [("1", "L1", "2")])),                     # + 100 nF high-frequency cap
    ("R108", ("F", [("2", "U2", "5")])),                     # buck feedback divider + feed-forward at FB
    ("R109", ("F", [("1", "U2", "5")])),
    ("C111", ("F", [("2", "U2", "5")])),
    ("L2", ("F", [("2", "U4", "5")])),                       # boost: L2 pad 2 right at TPS61023 SW (pin 5)
    ("C121", ("F", [("1", "U4", "6")])),                     # boost output 2x 22 uF at VOUT (the hot loop)
    ("C122", ("F", [("1", "U4", "6")])),
    ("C123", ("F", [("1", "U4", "6")])),                     # + 100 nF high-frequency cap
    ("C119", ("F", [("1", "U4", "3")])),                     # boost input 10 uF at VIN
    ("F1", ("F", [("1", "J1", "A4"), ("2", "U1", "5")])),    # USB VBUS: J1 -> F1 -> (D2 TVS) -> U1
    ("D2", ("F", [("1", "F1", "2")])),
    ("FB2", ("F", [("2", "U4", "3")])),                      # +3V3 -> boost input bead at U4 VIN
    ("R113", ("F", [("1", "U4", "1")])),                     # boost feedback divider at FB (pin 1)
    ("R112", ("F", [("2", "U4", "1")])),
    ("C124", ("F", [("2", "U4", "1")])),                     # feed-forward (DNP) beside the divider
    # J3 pin 1 (VREF_EXT input): PTC F3 and TVS D15 right at the pin (A2 block, review H1)
    ("F3", ("F", [("1", "J3", "1")])),
    ("D15", ("F", [("2", "F3", "2")])),
    # CAN bus in one line (design doc 6, red line 3): J4 -> D13 TVS -> SW4 termination -> L4 choke -> U21
    ("D13", ("F", [("1", "J4", "1"), ("2", "J4", "2")])),
    ("SW4", ("F", [("1", "D13", "1"), ("2", "D13", "2")])),
    ("L4", ("F", [("4", "SW4", "1"), ("3", "SW4", "2")])),
    ("U21", ("F", [("7", "L4", "1"), ("6", "L4", "2")])),
    ("C403", ("F", [("1", "U21", "3")])),                    # TCAN1044 VCC (5 V) 100 nF + 1 uF, VIO (3.3 V) 100 nF
    ("C402", ("F", [("1", "U21", "3")])),
    ("C401", ("F", [("1", "U21", "5")])),
    ("R402", ("F", [("1", "SW4", "4")])),                    # split termination right at SW4 pins 3/4
    ("R403", ("F", [("2", "SW4", "3")])),
    ("C404", ("F", [("1", "R402", "2"), ("1", "R403", "1")])),
])

PASSIVE_RE = re.compile(r"^(R|C|FB|F)\d+$|^D(2|7|8|14|15|16|17|18)$")


# ---------------------------------------------------------------------------------------------------
def V(x, y):
    return pcbnew.VECTOR2I_MM(OX + x, OY + y)


def export_netlist():
    fd, path = tempfile.mkstemp(suffix=".xml")
    os.close(fd)
    subprocess.run([KICAD_CLI, "sch", "export", "netlist", "--format", "kicadxml", "--output", path, ROOT_SCH],
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    return path


def parse_netlist(path):
    root = ET.parse(path).getroot()
    comps = collections.OrderedDict()
    for c in root.find("components"):
        props = {p.get("name"): p.get("value") for p in c.findall("property")}
        sp = c.find("sheetpath")
        fields = {f.get("name"): (f.text or "") for f in c.find("fields").findall("field")}
        comps[c.get("ref")] = dict(
            value=c.findtext("value"), fp=c.findtext("footprint"), fields=fields,
            sheet_tstamps=sp.get("tstamps"), uuid=c.findtext("tstamps").split()[0],
            dnp="dnp" in props, nobom="exclude_from_bom" in props,
            sheetname=props.get("Sheetname", ""), sheetfile=props.get("Sheetfile", ""))
    nets = collections.OrderedDict()
    for n in root.find("nets"):
        name = n.get("name")
        if name.startswith(("Net-(", "unconnected-(")):    # KiCad escapes "/" from pin names as {slash}
            name = name.replace("/", "{slash}")
        nets[name] = [(nd.get("ref"), nd.get("pin")) for nd in n.findall("node")]
    return comps, nets


def schematic_positions():
    """ref -> [(sheet_file, x, y)] of every placed symbol unit (multi-unit parts have several)."""
    pos = collections.defaultdict(list)
    for f in sorted(os.listdir(HERE)):
        if not f.endswith(".kicad_sch"):
            continue
        text = open(os.path.join(HERE, f)).read()
        for blk in text.split("\n\t(symbol\n")[1:]:
            m = re.match(r'\t\t\(lib_id "[^"]+"\)\n\t\t\(at ([-\d.]+) ([-\d.]+)', blk)
            r = re.search(r'\(property "Reference" "([^"]+)"', blk)
            if m and r and not r.group(1).startswith("#"):
                pos[r.group(1)].append((f, float(m.group(1)), float(m.group(2))))
    return pos


def load_fp(fpid):
    lib, name = fpid.split(":", 1)
    path = PROJ_LIBS.get(lib, os.path.join(SYS_FP, lib + ".pretty"))
    fp = pcbnew.FootprintLoad(path, name)
    if fp is None:
        raise RuntimeError("footprint not found: " + fpid)
    fp.SetFPID(pcbnew.LIB_ID(lib, name))
    return fp


# ---------------------------------------------------------------------------------------------------
class Placer:
    def __init__(self, board):
        self.board = board
        self.obst = {"F": [], "B": []}    # (x0, y0, x1, y1, ref) in board mm
        self.rel_cache = {}
        self.placed = {}                  # ref -> (x, y, rot, side)
        self.halo = {"F": [], "B": []}    # extra keep-outs for auto-placed parts only

    def _set(self, fp, x, y, rot, side):
        if (side == "B") != fp.IsFlipped():
            fp.Flip(fp.GetPosition(), pcbnew.FLIP_DIRECTION_TOP_BOTTOM)
        fp.SetOrientationDegrees(rot)
        fp.SetPosition(V(x, y))

    def courtyard(self, fp):
        layer = pcbnew.B_CrtYd if fp.IsFlipped() else pcbnew.F_CrtYd
        poly = fp.GetCourtyard(layer)
        bb = poly.BBox() if poly.OutlineCount() else fp.GetBoundingBox(False, False)
        return (pcbnew.ToMM(bb.GetLeft()) - OX, pcbnew.ToMM(bb.GetTop()) - OY,
                pcbnew.ToMM(bb.GetRight()) - OX, pcbnew.ToMM(bb.GetBottom()) - OY)

    def rel(self, fp, rot, side):
        key = (fp.GetReference(), rot, side)
        if key not in self.rel_cache:
            self._set(fp, 0.0, 0.0, rot, side)
            self.rel_cache[key] = self.courtyard(fp)
        return self.rel_cache[key]

    def back_rel(self, fp, rot, side):
        """Rects (relative to the footprint origin) of pads that also occupy the other side:
        plated / non-plated holes and copper on the opposite outer layer (e.g. an exposed-pad via field)."""
        key = ("back", fp.GetReference(), rot, side)
        if key not in self.rel_cache:
            self._set(fp, 0.0, 0.0, rot, side)
            other_cu = pcbnew.B_Cu if side == "F" else pcbnew.F_Cu
            rects = []
            for pad in fp.Pads():
                if pad.GetAttribute() in (pcbnew.PAD_ATTRIB_PTH, pcbnew.PAD_ATTRIB_NPTH) or pad.IsOnLayer(other_cu):
                    bb = pad.GetBoundingBox()
                    m = 0.25
                    rects.append((pcbnew.ToMM(bb.GetLeft()) - OX - m, pcbnew.ToMM(bb.GetTop()) - OY - m,
                                  pcbnew.ToMM(bb.GetRight()) - OX + m, pcbnew.ToMM(bb.GetBottom()) - OY + m))
            self.rel_cache[key] = rects
        return self.rel_cache[key]

    def fits(self, r, side, edge=True):
        x0, y0, x1, y1 = r
        if edge and (x0 < EDGE_MARGIN or y0 < EDGE_MARGIN or x1 > W - EDGE_MARGIN or y1 > H - EDGE_MARGIN):
            return False
        for o in self.obst[side] + self.halo[side]:
            if x0 < o[2] - 1e-6 and o[0] < x1 - 1e-6 and y0 < o[3] - 1e-6 and o[1] < y1 - 1e-6:
                return False
        return True

    def commit(self, fp, x, y, rot, side):
        self._set(fp, x, y, rot, side)
        ref = fp.GetReference()
        self.placed[ref] = (x, y, rot, side)
        x0, y0, x1, y1 = self.courtyard(fp)
        self.obst[side].append((x0, y0, x1, y1, ref))
        if ref.startswith("H"):                         # mounting holes block both sides
            self.obst["B"].append((x0, y0, x1, y1, ref))
        other = "B" if side == "F" else "F"
        other_cu = pcbnew.B_Cu if side == "F" else pcbnew.F_Cu
        for pad in fp.Pads():                           # holes and back-side copper block the other side too
            if pad.GetAttribute() in (pcbnew.PAD_ATTRIB_PTH, pcbnew.PAD_ATTRIB_NPTH) or pad.IsOnLayer(other_cu):
                bb = pad.GetBoundingBox()
                m = 0.25
                self.obst[other].append((pcbnew.ToMM(bb.GetLeft()) - OX - m, pcbnew.ToMM(bb.GetTop()) - OY - m,
                                         pcbnew.ToMM(bb.GetRight()) - OX + m, pcbnew.ToMM(bb.GetBottom()) - OY + m,
                                         ref + "-pad"))

    def fixed(self, fp, x, y, rot, side):
        self.commit(fp, x, y, rot, side)

    def find(self, fp, tx, ty, rots, side, rmax, step=0.25):
        """Nearest spot whose courtyard centre is near (tx, ty); returns (x, y, rot) or None."""
        rels = [(rot, self.rel(fp, rot, side)) for rot in rots]
        backs = {rot: self.back_rel(fp, rot, side) for rot in rots}
        other = "B" if side == "F" else "F"
        nmax = int(rmax / step)
        for ring in range(nmax + 1):
            cands = []
            if ring == 0:
                cands = [(0, 0)]
            else:
                for k in range(-ring, ring + 1):
                    cands += [(k, -ring), (k, ring)]
                for k in range(-ring + 1, ring):
                    cands += [(-ring, k), (ring, k)]
                cands.sort(key=lambda d: d[0] * d[0] + d[1] * d[1])
            for dx, dy in cands:
                cx, cy = tx + dx * step, ty + dy * step
                for rot, (a, b, c, d) in rels:
                    ox, oy = cx - (a + c) / 2.0, cy - (b + d) / 2.0     # footprint origin for this centre
                    if self.fits((ox + a, oy + b, ox + c, oy + d), side) and all(
                            self.fits((ox + e, oy + f, ox + g, oy + h), other, edge=False)
                            for e, f, g, h in backs[rot]):
                        return ox, oy, rot
        return None


# ---------------------------------------------------------------------------------------------------
def build(force=False):
    if os.path.exists(OUT_PCB) and not force:
        text = open(OUT_PCB).read()
        if re.search(r"^\t\((segment|arc|via)\b", text, re.M):     # top-level tracks/vias only (zones are ours)
            raise SystemExit("refusing to overwrite %s: it already has tracks or vias (pass --force)" % OUT_PCB)
    comps, nets = parse_netlist(export_netlist())
    spos = schematic_positions()

    board = pcbnew.BOARD()
    board.SetCopperLayerCount(4)
    board.GetDesignSettings().SetBoardThickness(pcbnew.FromMM(1.6))
    tb = board.GetTitleBlock()
    tb.SetTitle("USB BusTool EVT v1.2 (HPM6360)")
    tb.SetRevision("EVT v1.2 placement")
    tb.SetComment(0, "JLC04161H-3313 4L 1.6 mm (to confirm), 60 x 40 mm, layout A")

    netinfo = {}
    for name in nets:
        ni = pcbnew.NETINFO_ITEM(board, name)
        board.Add(ni)
        netinfo[name] = ni
    pin2net = {(r, p): n for n, nodes in nets.items() for r, p in nodes}

    fps = {}
    for ref, c in comps.items():
        fp = load_fp(c["fp"])
        fp.SetReference(ref)
        fp.SetValue(c["value"])
        fp.SetPath(pcbnew.KIID_PATH(c["sheet_tstamps"] + c["uuid"]))
        fp.SetSheetname(c["sheetname"])
        fp.SetSheetfile(c["sheetfile"])
        fp.SetDNP(c["dnp"])                       # copy the symbol's flags and fields (parity check)
        fp.SetExcludedFromBOM(c["nobom"])
        for fname in ("Datasheet", "Description"):
            if fp.HasField(fname):
                fp.SetField(fname, c["fields"].get(fname, ""))
        for pad in fp.Pads():
            n = pin2net.get((ref, pad.GetNumber()))
            if n:
                pad.SetNet(netinfo[n])
        board.Add(fp)
        fps[ref] = fp
    for h in ("H1", "H2", "H3", "H4"):                  # board-only mounting holes (not in the schematic)
        fp = load_fp("MountingHole:MountingHole_2.2mm_M2")
        fp.SetReference(h)
        fp.SetValue("M2")
        fp.SetBoardOnly(True)
        fp.SetExcludedFromBOM(True)
        fp.SetExcludedFromPosFiles(True)
        board.Add(fp)
        fps[h] = fp

    edge = pcbnew.PCB_SHAPE(board)
    edge.SetShape(pcbnew.SHAPE_T_RECT)
    edge.SetStart(V(0, 0))
    edge.SetEnd(V(W, H))
    edge.SetLayer(pcbnew.Edge_Cuts)
    edge.SetWidth(pcbnew.FromMM(0.1))
    board.Add(edge)

    pl = Placer(board)
    for ref, (x, y, rot, side) in FIXED.items():
        pl.fixed(fps[ref], x, y, rot, side)
    ux0, uy0, ux1, uy1 = pl.courtyard(fps["U7"])
    pl.halo["F"].append((ux0 - U7_HALO, uy0 - U7_HALO, ux1 + U7_HALO, uy1 + U7_HALO, "U7-halo"))

    def pad_xy(fp, num):
        for pd in fp.Pads():
            if pd.GetNumber() == num:
                return pcbnew.ToMM(pd.GetPosition().x) - OX, pcbnew.ToMM(pd.GetPosition().y) - OY
        raise KeyError("%s pad %s" % (fp.GetReference(), num))

    def pull(ref):
        side, pairs = PULL[ref]
        fp = fps[ref]
        targets = [(pad_xy(fps[o], op), mp) for mp, o, op in pairs]
        best = None
        for rot in (0, 90, 180, 270):
            a, b, c, d = pl.rel(fp, rot, side)
            pl._set(fp, 0.0, 0.0, rot, side)
            ccx, ccy = (a + c) / 2.0, (b + d) / 2.0
            offs = [(pad_xy(fp, mp)[0] - ccx, pad_xy(fp, mp)[1] - ccy) for _, mp in targets]
            tx = sum(tp[0] - of[0] for (tp, _), of in zip(targets, offs)) / len(targets)
            ty = sum(tp[1] - of[1] for (tp, _), of in zip(targets, offs)) / len(targets)
            res = pl.find(fp, tx, ty, (rot,), side, rmax=10.0)
            if res is None:
                continue
            pl._set(fp, res[0], res[1], rot, side)
            cost = sum(math.hypot(pad_xy(fp, mp)[0] - tp[0], pad_xy(fp, mp)[1] - tp[1]) for tp, mp in targets)
            if best is None or cost < best[0]:
                best = (cost, res)
        if best is None:
            raise RuntimeError("no room for " + ref)
        pl.commit(fp, best[1][0], best[1][1], best[1][2], side)

    def pull_ready():
        """Place every pulled part whose reference parts are already on the board (keeps PULL order)."""
        for ref, (_, pairs) in PULL.items():
            if ref not in pl.placed and all(o in pl.placed for _, o, _ in pairs):
                pull(ref)

    def anchor(ref):
        x, y, rots, side = ANCHOR[ref]
        res = pl.find(fps[ref], x, y, rots, side, rmax=10.0)
        if res is None:
            raise RuntimeError("no room for " + ref)
        pl.commit(fps[ref], res[0], res[1], res[2], side)

    for ref in ANCHOR_FIRST:  # Flash + 1.2 V inductor keep the spot next to U7's right side
        anchor(ref)
    pull_ready()            # CAN chain / J3.1 protection only depend on fixed parts: in before the other ICs
    for ref in ANCHOR:
        if ref not in pl.placed:
            anchor(ref)
    pull_ready()
    left = [r for r in PULL if r not in pl.placed]
    if left:
        raise RuntimeError("pulled parts with unplaced references: " + ", ".join(left))

    # ---- owners for passives: connected non-passive part nearest on the schematic ----
    ref_nets = collections.defaultdict(set)
    for n, nodes in nets.items():
        for r, p in nodes:
            ref_nets[r].add(n)
    net_refs = {n: {r for r, p in nodes} for n, nodes in nets.items()}

    def sch_dist(a, b):
        best = 1e9
        for fa, xa, ya in spos.get(a, []):
            for fb, xb, yb in spos.get(b, []):
                d = math.hypot(xa - xb, ya - yb) + (0 if fa == fb else 1000)
                best = min(best, d)
        return best

    passives = [r for r in comps if PASSIVE_RE.match(r) and r not in pl.placed]
    is_passive = set(passives)
    cap_used = collections.Counter()      # (owner, net) -> caps already assigned
    pad_used = collections.Counter()      # (owner, pad number) -> parts already anchored there
    pad_xy_used = collections.defaultdict(list)   # (owner, net) -> positions of pads already served

    def owner_of(p):
        best = None
        for n in sorted(ref_nets[p]):
            if n == "GND":
                continue
            for o in net_refs[n]:
                if o == p or o in is_passive or o.startswith("TP"):   # test pads never own parts
                    continue
                cost = sch_dist(p, o)
                if p.startswith("C"):
                    capacity = sum(1 for r, _ in nets[n] if r == o)
                    if cap_used[(o, n)] >= capacity:
                        cost += 2000
                if best is None or cost < best[0]:
                    best = (cost, o, n)
        if best is None:          # only touches other passives: inherit from the nearest one on the schematic
            nb = [q for n in ref_nets[p] if n != "GND" for q in net_refs[n] if q != p and q in is_passive]
            nb.sort(key=lambda q: sch_dist(p, q))
            return None if not nb else ("via", nb[0], None)
        return best

    def has_power_net(p):
        return any(n.startswith("+") or n in ("VREF_BUS",) for n in ref_nets[p])

    order = {r: i for i, r in enumerate(list(FIXED) + list(ANCHOR) + list(PULL))}

    def prelim_owner_rank(p):
        cands = [(sch_dist(p, o), o) for n in ref_nets[p] if n != "GND" for o in net_refs[n]
                 if o != p and o not in is_passive and not o.startswith("TP")]
        return order.get(min(cands)[1], len(order)) if cands else len(order) + 1

    passives.sort(key=lambda p: (prelim_owner_rank(p), 0 if p.startswith("C") and has_power_net(p) else 1,
                                 int(re.sub(r"\D", "", p) or 0)))
    pending = list(passives)
    moved = []
    for _round in range(3):
        later = []
        for p in pending:
            ob = owner_of(p)
            if ob is None:
                later.append(p)
                continue
            if ob[0] == "via":
                q = ob[1]
                if q not in pl.placed:
                    later.append(p)
                    continue
                owner, net = q, None
            else:
                _, owner, net = ob
                if owner not in pl.placed:
                    later.append(p)
                    continue
                if p.startswith("C"):
                    cap_used[(owner, net)] += 1
            ofp = fps[owner]
            oside = pl.placed[owner][3]
            pads = [pd for pd in ofp.Pads() if net is None or pd.GetNetname() == net] or list(ofp.Pads())
            used_xy = pad_xy_used[(owner, net)]

            def spread_key(pd):           # least-used pad first, then the one farthest from pads already served
                x, y = pcbnew.ToMM(pd.GetPosition().x), pcbnew.ToMM(pd.GetPosition().y)
                far = min([math.hypot(x - ux, y - uy) for ux, uy in used_xy] or [1e9])
                return (pad_used[(owner, pd.GetNumber())], -far, pd.GetNumber())
            pads.sort(key=spread_key)
            pd = pads[0]
            pad_used[(owner, pd.GetNumber())] += 1
            used_xy.append((pcbnew.ToMM(pd.GetPosition().x), pcbnew.ToMM(pd.GetPosition().y)))
            px, py = pcbnew.ToMM(pd.GetPosition().x) - OX, pcbnew.ToMM(pd.GetPosition().y) - OY
            ox0, oy0, ox1, oy1 = pl.courtyard(ofp)
            ocx, ocy = (ox0 + ox1) / 2.0, (oy0 + oy1) / 2.0
            side = "B" if owner == "U7" else oside
            if side != oside:                     # under the owner: pull U7_CAP_INSET in from the pad
                if abs(px - ocx) >= abs(py - ocy):
                    tx, ty = px - math.copysign(U7_CAP_INSET, px - ocx), py
                else:
                    tx, ty = px, py - math.copysign(U7_CAP_INSET, py - ocy)
            else:                                 # just outside the owner's courtyard, level with the pad
                if abs(px - ocx) / max(ox1 - ox0, 1e-3) >= abs(py - ocy) / max(oy1 - oy0, 1e-3):
                    tx, ty = (ox1 + 0.6 if px > ocx else ox0 - 0.6), py
                else:
                    tx, ty = px, (oy1 + 0.6 if py > ocy else oy0 - 0.6)
            res = pl.find(fps[p], tx, ty, (0, 90), side, rmax=6.0)
            if res is None:
                other = "B" if side == "F" else "F"
                res = pl.find(fps[p], tx, ty, (0, 90), other, rmax=6.0)
                side = other if res else side
            if res is None:
                res = pl.find(fps[p], tx, ty, (0, 90), side, rmax=30.0)
            if res is None:
                raise RuntimeError("no room for " + p)
            pl.commit(fps[p], res[0], res[1], res[2], side)
            cx0, cy0, cx1, cy1 = pl.courtyard(fps[p])
            moved.append((math.hypot((cx0 + cx1) / 2 - tx, (cy0 + cy1) / 2 - ty), p, owner, side))
        pending = later
        if not pending:
            break
    if pending:
        raise RuntimeError("unplaced: " + ", ".join(pending))

    missing = [r for r in fps if r not in pl.placed]
    if missing:
        raise RuntimeError("not placed: " + ", ".join(missing))

    for layer, net in PLANES:                          # inner reference planes (filled by KiCad / kct later)
        z = pcbnew.ZONE(board)
        z.SetLayer(layer)
        z.SetNetCode(netinfo[net].GetNetCode())
        z.SetZoneName("%s plane" % net)
        z.SetMinThickness(pcbnew.FromMM(0.2))
        z.SetThermalReliefGap(pcbnew.FromMM(0.25))
        z.SetThermalReliefSpokeWidth(pcbnew.FromMM(0.3))
        z.SetPadConnection(pcbnew.ZONE_CONNECTION_THERMAL)
        z.SetIslandRemovalMode(pcbnew.ISLAND_REMOVAL_MODE_ALWAYS)
        ol = z.Outline()
        ol.NewOutline()
        for x, y in ((0, 0), (W, 0), (W, H), (0, H)):
            ol.Append(V(x, y))
        board.Add(z)

    board.Save(OUT_PCB)
    add_stackup(OUT_PCB)
    write_net_classes(nets)

    moved.sort(reverse=True)
    print("placed %d footprints; passives farthest from their target:" % len(pl.placed))
    for d, p, o, s in moved[:12]:
        print("  %-6s %4.1f mm from target (owner %s, side %s)" % (p, d, o, s))
    for side in ("F", "B"):
        area = sum((o[2] - o[0]) * (o[3] - o[1]) for o in pl.obst[side] if not o[4].endswith("-pad"))
        print("  %s courtyard area %.0f mm2 (%.0f%% of board)" % (side, area, area / (W * H) * 100))


# ---- net classes: one definition feeds both the KiCad project (DRC) and kct route (--net-class-map) ----
# (name, track mm, clearance mm, diff-pair width/gap or None, net-name patterns matched on the sheet-local name)
PLANES = ((pcbnew.In1_Cu, "GND"), (pcbnew.In2_Cu, "+3V3"))   # L2 solid GND, L3 +3V3 (design doc 6)
NETCLASSES = [
    ("Power", 0.40, 0.15, None, ["+5V_USB", "Net-(D2-K)", "+5V_USB_PROT", "Net-(U2-LX)", "+3V3", "+3V3_BST",
                                  "Net-(U4-SW)", "+5V_CLEAN", "+1V2_SOC", "Net-(U7A-DCDC_LP)"]),
    ("Vref", 0.30, 0.15, None, ["VREF_BUS", "VREF_J2", "VREF_EXT", "VREF_EXT_PROT", "SEL_EXT", "SEL_1V8", "SEL_3V3",
                                 "+3V3_LIM", "+5V_LIM", "+1V8_REF", "Net-(U3-V_{OUT})", "VJ_P", "VJ_S", "Net-(Q2-D)",
                                 "Net-(Q4-D)", "Net-(D15-A2)", "VX_S", "Net-(U25-VIN)", "Net-(U27-VIN)", "+3V3_ANA"]),
    ("USB", 0.14, 0.15, (0.14, 0.15), ["USB_DP", "USB_DN"]),          # ~90 ohm on JLC04161H-3313 (estimate)
    ("CAN", 0.25, 0.20, (0.25, 0.20), ["CANH_BUS", "CANL_BUS", "Net-(U21-CANH)", "Net-(U21-CANL)"]),
]
DEFAULT_CLASS = (0.15, 0.127)        # track, clearance for every other signal
VIA = (0.45, 0.2)                    # diameter, drill (JLC 4-layer minimum per kct jlcpcb profile)
NECK = 0.15                          # wide classes neck down to this at fine-pitch pads


def write_net_classes(nets):
    """KiCad project net classes + patterns, and the kct router sidecar sch/net_class_map.json."""
    import json
    pro_path = os.path.join(HERE, "usb_bustool_evt.kicad_pro")
    pro = json.load(open(pro_path))
    ns = pro["net_settings"]
    base = dict(ns["classes"][0])
    base.update(name="Default", track_width=DEFAULT_CLASS[0], clearance=DEFAULT_CLASS[1],
                via_diameter=VIA[0], via_drill=VIA[1], diff_pair_width=0.15, diff_pair_gap=0.15)
    classes = [base]
    patterns = []
    for name, tw, cl, dp, pats in NETCLASSES:
        c = dict(base)
        c.update(name=name, track_width=tw, clearance=cl)
        if dp:
            c.update(diff_pair_width=dp[0], diff_pair_gap=dp[1])
        classes.append(c)
        for p in pats:   # kct accepts literal / * / ? only, never two wildcards in a row: one punctuation
            lit = re.sub(r"[^A-Za-z0-9_\-]+", lambda m: "?" if len(m.group(0)) == 1 else "*", p)   # char -> ?, a run -> *
            patterns.append({"netclass": name, "pattern": lit if p.startswith(("+", "Net-")) else "*" + lit})
    ns["classes"] = classes
    ns["netclass_patterns"] = patterns
    rules = pro["board"]["design_settings"]["rules"]   # generate_schematic.py rewrites these to 0.3 / 0.25
    rules["min_through_hole_diameter"] = rules["min_via_hole"] = VIA[1]
    with open(pro_path, "w") as f:
        json.dump(pro, f, indent=2, ensure_ascii=False)
        f.write("\n")

    local = {n.split("/")[-1]: n for n in nets}
    side = {"_comment": "Generated by sch/build_pcb.py: kct route --net-class-map input (net -> NetClassRouting)."}
    for name, tw, cl, dp, pats in NETCLASSES:
        for p in pats:
            if p in local:
                e = {"name": name, "trace_width": tw, "clearance": cl, "via_size": VIA[0]}
                if tw > NECK:
                    e["neck_trace_width"] = NECK
                if dp:
                    e["intra_pair_clearance"] = dp[1]
                side[p] = e
    for net, _ in [(n, None) for _, n in PLANES]:
        side[net] = {"name": "Plane", "trace_width": 0.3, "clearance": 0.15, "via_size": VIA[0],
                     "neck_trace_width": NECK, "is_pour_net": True, "route_via": "pour"}
    with open(os.path.join(HERE, "net_class_map.json"), "w") as f:
        json.dump(side, f, indent=2)
        f.write("\n")


STACKUP = """\t\t(stackup
\t\t\t(layer "F.SilkS" (type "Top Silk Screen"))
\t\t\t(layer "F.Paste" (type "Top Solder Paste"))
\t\t\t(layer "F.Mask" (type "Top Solder Mask") (thickness 0.01))
\t\t\t(layer "F.Cu" (type "copper") (thickness 0.035))
\t\t\t(layer "dielectric 1" (type "prepreg") (thickness 0.1) (material "3313") (epsilon_r 4.1) (loss_tangent 0.02))
\t\t\t(layer "In1.Cu" (type "copper") (thickness 0.0152))
\t\t\t(layer "dielectric 2" (type "core") (thickness 1.265) (material "FR4") (epsilon_r 4.5) (loss_tangent 0.02))
\t\t\t(layer "In2.Cu" (type "copper") (thickness 0.0152))
\t\t\t(layer "dielectric 3" (type "prepreg") (thickness 0.1) (material "3313") (epsilon_r 4.1) (loss_tangent 0.02))
\t\t\t(layer "B.Cu" (type "copper") (thickness 0.035))
\t\t\t(layer "B.Mask" (type "Bottom Solder Mask") (thickness 0.01))
\t\t\t(layer "B.Paste" (type "Bottom Solder Paste"))
\t\t\t(layer "B.SilkS" (type "Bottom Silk Screen"))
\t\t\t(copper_finish "None")
\t\t\t(dielectric_constraints no)
\t\t)
"""


def add_stackup(path):
    """pcbnew's SWIG layer does not expose BOARD_STACKUP, so write the JLC04161H-3313 stack as text.
    Layer data: 3313 prepreg ~0.1 mm (er ~4.1), 1.265 mm core -- to confirm in the JLC impedance calculator."""
    text = open(path).read()
    if "(stackup" in text:
        return
    i = text.index("\t(setup\n") + len("\t(setup\n")
    open(path, "w").write(text[:i] + STACKUP + text[i:])


if __name__ == "__main__":
    import sys
    if "--net-classes-only" in sys.argv:   # generate_schematic.py wipes them from .kicad_pro; board left untouched
        write_net_classes(parse_netlist(export_netlist())[1])
    else:
        build(force="--force" in sys.argv)
