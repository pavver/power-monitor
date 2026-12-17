"""Symbols from KiCad's own libraries: their definition, flattened, and where
each pin ends once the symbol is placed on the sheet."""

import copy
from dataclasses import dataclass
from functools import cache
from pathlib import Path

from sexp import Q, find, first, parse

SYMBOLS = Path("/usr/share/kicad/symbols")


@cache
def _library(name):
    return parse((SYMBOLS / f"{name}.kicad_sym").read_text())


def _raw(lib, name):
    for sym in find(_library(lib), "symbol"):
        if sym[1] == name:
            return sym
    raise KeyError(f"{lib}:{name}")


def definition(lib_id):
    """The symbol as a schematic's lib_symbols holds it: named lib:name, with a
    derived symbol (extends) merged into its base."""
    lib, name = lib_id.split(":")
    sym = copy.deepcopy(_raw(lib, name))
    parent = first(sym, "extends")
    if parent:
        base = copy.deepcopy(definition(f"{lib}:{parent[1]}"))
        own = {p[1]: p for p in find(sym, "property")}
        merged = [Q(lib_id)]
        for item in base[2:]:
            if isinstance(item, list) and item[0] == "property" and item[1] in own:
                merged.append(own.pop(item[1]))
            elif isinstance(item, list) and item[0] == "symbol":
                item[1] = Q(item[1].replace(parent[1], name, 1))
                merged.append(item)
            else:
                merged.append(item)
        merged[1:1] = list(own.values())
        sym = ["symbol", *merged]
    else:
        sym[1] = Q(lib_id)
    for unit in find(sym, "symbol"):
        unit[1] = Q(unit[1].split(":")[-1])
    return sym


@dataclass(frozen=True)
class Pin:
    number: str
    name: str
    kind: str
    x: float  # where the wire attaches, library coordinates (y up)
    y: float
    angle: int  # from that end toward the body
    hidden: bool


def pins(lib_id):
    found = []
    for unit in find(definition(lib_id), "symbol"):
        for p in find(unit, "pin"):
            at = first(p, "at")
            found.append(Pin(str(first(p, "number")[1]), str(first(p, "name")[1]), p[1],
                             float(at[1]), float(at[2]), int(float(at[3])), first(p, "hide") is not None
                             or "hide" in p))
    return found


def turn(dx, dy, rot):
    """A sheet vector (y down) turned counterclockwise on screen by rot."""
    for _ in range(rot // 90 % 4):
        dx, dy = dy, -dx
    return dx, dy


def place(pin, at, rot):
    """Where the pin ends on the sheet, and the way out of the body (degrees,
    counterclockwise, 0 = right)."""
    dx, dy = turn(pin.x, -pin.y, rot)
    out = (pin.angle + 180 + rot) % 360
    return (round(at[0] + dx, 2), round(at[1] + dy, 2)), out
