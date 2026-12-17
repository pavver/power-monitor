"""Writes a KiCad schematic from parts placed by hand and their nets.

Every pin gets a net label (or a power symbol, or a no-connect flag) at its
end, so connections never depend on drawn wires.
"""

import json
import uuid
from dataclasses import dataclass, field

import library
from sexp import Q, dump

ROOT = uuid.UUID("6f1d2c4e-61a5-4c1f-9b77-2b9a0c6e0b20")

# Power nets drawn as KiCad power symbols; each symbol's body points this way
# (degrees, counterclockwise) when it is not rotated.
POWER = {"GND": ("power:GND", 270), "+3V3": ("power:+3V3", 90)}


def uid(*key):
    return Q(str(uuid.uuid5(ROOT, "/".join(map(str, key)))))


def font(size=1.27, justify=None, hide=False):
    eff = ["effects", ["font", ["size", size, size]]]
    if justify:
        eff.append(["justify", *justify])
    if hide:
        eff.append(["hide", "yes"])
    return eff


@dataclass
class Part:
    ref: str
    lib_id: str
    value: str
    at: tuple
    nets: dict  # pin number or name -> net
    footprint: str = ""
    rot: int = 0
    lcsc: str = ""
    note: str = ""
    nc: bool = False  # flag every pin not in nets as no-connect
    fields: dict = field(default_factory=dict)


class Sheet:
    def __init__(self, project, title, paper="A3"):
        self.project, self.title, self.paper = project, title, paper
        self.parts, self.texts, self.flags = [], [], []
        self.power_count = 0

    def add(self, *parts):
        self.parts.extend(parts)

    def text(self, at, words, size=1.27):
        self.texts.append((at, words, size))

    def flag(self, net, at, rot=0):
        """A PWR_FLAG: the net is fed from outside the sheet (a connector)."""
        self.flags.append((net, at, rot))

    # Wiring

    def connections(self, part):
        """(pin, sheet point, way out, net or None) for every pin of the part."""
        pins = library.pins(part.lib_id)
        by_number = {p.number: p for p in pins}
        by_name = {}
        for p in pins:
            by_name.setdefault(p.name, []).append(p)
        assigned = {}
        for key, net in part.nets.items():
            key = str(key)
            chosen = [by_number[key]] if key in by_number else by_name.get(key)
            if not chosen:
                raise KeyError(f"{part.ref}: no pin {key} in {part.lib_id}")
            for p in chosen:
                if p.number in assigned:
                    raise ValueError(f"{part.ref}: pin {p.number} given twice")
                assigned[p.number] = net
        if not part.nc:
            missing = [p.number for p in pins if p.number not in assigned and p.kind != "no_connect"]
            if missing:
                raise ValueError(f"{part.ref}: pins {missing} have no net")
        out = []
        for p in pins:
            point, way = library.place(p, part.at, part.rot)
            out.append((p, point, way, assigned.get(p.number)))
        return out

    # Output

    def symbol(self, lib_id, ref, value, at, rot, footprint, extra, pins, in_bom=True):
        if rot % 180:  # lying down: names above and below
            ref_at, val_at, just = (at[0], at[1] - 2.54), (at[0], at[1] + 3.81), []
        else:
            ref_at, val_at, just = (at[0] + 2.54, at[1] - 1.27), (at[0] + 2.54, at[1] + 1.27), ["left"]
        props = [("Reference", ref, ref_at, not ref.startswith("#")),
                 ("Value", value, val_at, True),
                 ("Footprint", footprint, at, False),
                 ("Datasheet", "", at, False)]
        props += [(k, v, at, False) for k, v in extra.items() if v]
        node = ["symbol", ["lib_id", Q(lib_id)], ["at", at[0], at[1], rot], ["unit", 1],
                ["exclude_from_sim", "no"], ["in_bom", "yes" if in_bom else "no"], ["on_board", "yes" if in_bom else "no"],
                ["dnp", "no"], ["uuid", uid("sym", ref)]]
        for name, val, pos, shown in props:
            node.append(["property", Q(name), Q(val), ["at", pos[0], pos[1], 0],
                         font(justify=just if name in ("Reference", "Value") else ["left"], hide=not shown)])
        for number in pins:
            node.append(["pin", Q(number), ["uuid", uid("pin", ref, number)]])
        node.append(["instances", ["project", Q(self.project),
                                   ["path", Q(f"/{ROOT}"), ["reference", Q(ref)], ["unit", 1]]]])
        return node

    def power(self, net, point, way):
        lib_id, natural = POWER[net]
        self.power_count += 1
        ref = f"#PWR{self.power_count:03d}"
        rot = (way - natural) % 360
        return self.symbol(lib_id, ref, net, point, rot, "", {}, ["1"], in_bom=False)

    def label(self, net, point, way):
        justify = ["left", "bottom"] if way in (0, 90) else ["right", "bottom"]
        return ["label", Q(net), ["at", point[0], point[1], way], font(justify=justify),
                ["uuid", uid("label", net, *point)]]

    def document(self):
        used = {p.lib_id for p in self.parts} | {POWER[n][0] for n in POWER} | {"power:PWR_FLAG"}
        body = [["lib_symbols", *[library.definition(lib) for lib in sorted(used)]]]
        seen = set()
        for part in self.parts:
            conns = self.connections(part)
            extra = {"LCSC": part.lcsc, "Note": part.note, **part.fields}
            body.append(self.symbol(part.lib_id, part.ref, part.value, part.at, part.rot, part.footprint,
                                    extra, sorted({c[0].number for c in conns})))
            for pin, point, way, net in conns:
                if point in seen:  # stacked pins share one end
                    continue
                seen.add(point)
                if net is None:
                    body.append(["no_connect", ["at", *point], ["uuid", uid("nc", *point)]])
                elif net in POWER:
                    body.append(self.power(net, point, way))
                else:
                    body.append(self.label(net, point, way))
        for i, (net, at, rot) in enumerate(self.flags):
            body.append(self.symbol("power:PWR_FLAG", f"#FLG{i + 1:02d}", "PWR_FLAG", at, rot, "", {}, ["1"],
                                    in_bom=False))
            body.append(self.power(net, at, (rot + 270) % 360) if net in POWER else self.label(net, at, 270))
        for at, words, size in self.texts:
            body.append(["text", Q(words), ["exclude_from_sim", "no"], ["at", at[0], at[1], 0],
                         font(size, justify=["left", "top"]), ["uuid", uid("text", *at)]])
        head = ["kicad_sch", ["version", 20250114], ["generator", Q("board-v2")], ["generator_version", Q("10.0")],
                ["uuid", Q(str(ROOT))], ["paper", Q(self.paper)],
                ["title_block", ["title", Q(self.title)], ["rev", Q("2")]]]
        tail = [["sheet_instances", ["path", Q("/"), ["page", Q("1")]]], ["embedded_fonts", "no"]]
        return dump(head + body + tail) + "\n"


def project(name):
    return json.dumps({"meta": {"filename": f"{name}.kicad_pro", "version": 3},
                       "sheets": [[str(ROOT), "Root"]]}, indent=2) + "\n"
