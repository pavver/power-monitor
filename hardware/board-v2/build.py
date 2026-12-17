"""Writes the KiCad project and checks it.

    python3 hardware/board-v2/build.py

Writes power-monitor-v2.kicad_sch/.kicad_pro, then:
- KiCad's ERC must find nothing;
- the netlist KiCad exports must put each line on the module pin the firmware
  uses (power-core/src/serial.rs and pins.rs);
- out/ gets the schematic as PDF and SVG, and the BOM for JLCPCB.
"""

import csv
import json
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

import circuit
from schematic import project
from sexp import find, first, parse

HERE = Path(__file__).parent
REPO = HERE.parent.parent
NAME = "power-monitor-v2"
OUT = HERE / "out"


def firmware_pins():
    """Line name -> GPIO, read from the firmware's own constants."""
    serial = (REPO / "power-core/src/serial.rs").read_text()
    chips = {}
    for name, body in re.findall(r"pub const (\w+): Chip = Chip \{(.*?)\};", serial, re.S):
        fields = dict(re.findall(r"(tx|rx|de): (?:Some\()?(\d+)", body))
        chips[name] = {k: int(v) for k, v in fields.items()}
    pins = (REPO / "power-core/src/pins.rs").read_text()
    board = dict(re.findall(r"(mains1|mains2|battery): (\d+),", pins.split("pub const BREADBOARD")[1]))
    want = {"BAT_SENSE": int(board["battery"]), "MAINS1": int(board["mains1"]), "MAINS2": int(board["mains2"])}
    for chip, line in [("INVERTER_RS485", "INV485"), ("INVERTER_RS232", "INV232"), ("BMS_RS485", "BMS485"),
                       ("BMS_TTL", "TTL")]:
        for k, v in chips[chip].items():
            want[f"{line}_{k.upper()}"] = v
    return want


def netlist(path):
    nets = defaultdict(set)
    for net in find(first(parse(path.read_text()), "nets"), "net"):
        name = str(first(net, "name")[1]).lstrip("/")
        for node in find(net, "node"):
            nets[name].add((str(first(node, "ref")[1]), str(first(node, "pin")[1])))
    return nets


def module_pin(gpio):
    from library import pins
    name = circuit.MODULE_NAME.get(gpio, f"IO{gpio}")
    return next(p.number for p in pins("RF_Module:ESP32-WROOM-32E") if p.name == name)


def check(sch):
    problems = []
    if circuit.GPIO != firmware_pins():
        problems.append(f"circuit.GPIO {circuit.GPIO} differs from the firmware's {firmware_pins()}")
    erc = OUT / "erc.json"
    subprocess.run(["kicad-cli", "sch", "erc", "--severity-all", "--format", "json", "-o", erc, sch], check=True,
                   capture_output=True)
    for sheet in json.loads(erc.read_text())["sheets"]:
        for v in sheet["violations"]:
            problems.append(f"ERC {v['type']}: {v['description']} {[i['description'] for i in v['items']]}")
    net = OUT / f"{NAME}.net"
    subprocess.run(["kicad-cli", "sch", "export", "netlist", "-o", net, sch], check=True, capture_output=True)
    nets = netlist(net)
    module = next(p.ref for p in circuit.build().sheet.parts if p.lib_id.startswith("RF_Module"))
    for line, gpio in circuit.GPIO.items():
        if (module, module_pin(gpio)) not in nets.get(line, ()):
            problems.append(f"{line} is not on GPIO{gpio}")
        if len(nets.get(line, ())) < 2:
            problems.append(f"{line} reaches nothing but the module")
    return problems


def bom(sheet, path):
    groups = defaultdict(list)
    for p in sheet.parts:
        groups[(p.value, p.footprint, p.lcsc)].append(p.ref)
    with path.open("w", newline="") as f:
        w = csv.writer(f)
        w.writerow(["Comment", "Designator", "Footprint", "LCSC Part #"])
        for (value, fp, lcsc), refs in sorted(groups.items(), key=lambda g: g[1][0]):
            w.writerow([value, ",".join(refs), fp.split(":")[-1], lcsc])


def main():
    OUT.mkdir(exist_ok=True)
    board = circuit.build()
    sch = HERE / f"{NAME}.kicad_sch"
    sch.write_text(board.sheet.document())
    pro = HERE / f"{NAME}.kicad_pro"
    if not pro.exists():
        pro.write_text(project(NAME))
    bom(board.sheet, OUT / "bom-jlcpcb.csv")
    subprocess.run(["kicad-cli", "sch", "export", "pdf", "-o", OUT / f"{NAME}.pdf", sch], check=True,
                   capture_output=True)
    subprocess.run(["kicad-cli", "sch", "export", "svg", "-o", OUT, sch], check=True, capture_output=True)
    problems = check(sch)
    for p in problems:
        print(p)
    print(f"{len(board.sheet.parts)} parts, {len(problems)} problems")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
