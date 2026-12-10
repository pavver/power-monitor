#!/usr/bin/env python3
"""Fails when a function of the firmware reads its stack-passed arguments
from a realigned stack pointer.

The Xtensa LLVM backend miscompiles a function that needs a stack aligned
beyond 16 bytes (a local of std's mpsc channel is aligned to 64): after
`entry` it moves a1 up to the alignment and then reads the arguments the
caller passed on the stack at `a1 + frame`, measured from the moved a1, so
it gets whatever lies there. Arguments beyond the six registers a2..a7
(the return slot counts) go on the stack. The device crashed this way on
its first Wi-Fi join: network::start got a broken Sender.

    python3 firmware/check-stack-args.py target/xtensa-esp32-espidf/release/power-monitor
"""

import struct
import sys

# Instructions are 3 bytes, the narrow ones (op0 8..13) 2.
NARROW = range(8, 14)
# A realignment, if any, comes right after `entry`.
PROLOGUE = 8


def sections(elf):
    shoff, = struct.unpack_from("<I", elf, 0x20)
    shentsize, shnum = struct.unpack_from("<HH", elf, 0x2E)
    return [struct.unpack_from("<10I", elf, shoff + i * shentsize) for i in range(shnum)]


def functions(elf, secs):
    """(name, address, size) of every defined function."""
    for sec in secs:
        if sec[1] != 2:  # SHT_SYMTAB
            continue
        names = secs[sec[6]]  # its string table
        for off in range(sec[4], sec[4] + sec[5], 16):
            name, value, size, info, _, shndx = struct.unpack_from("<IIIBBH", elf, off)
            if info & 0xF == 2 and size and shndx:  # STT_FUNC, defined
                end = elf.index(b"\0", names[4] + name)
                yield elf[names[4] + name:end].decode(errors="replace"), value, size


def code_at(elf, secs, addr, size):
    for sec in secs:
        if sec[1] == 1 and sec[3] <= addr < sec[3] + sec[5]:  # SHT_PROGBITS
            start = sec[4] + addr - sec[3]
            return elf[start:start + size]
    return b""


def instructions(code):
    at = 0
    while at + 2 <= len(code):
        length = 2 if code[at] & 0xF in NARROW else 3
        word = int.from_bytes(code[at:at + length], "little")
        yield length, word
        at += length


def misread(code):
    """The stack argument offsets read after a realignment, else []."""
    ins = list(instructions(code))
    if not ins or ins[0][0] != 3 or ins[0][1] & 0xFF != 0x36:  # entry
        return []
    frame = (ins[0][1] >> 12) * 8
    realigned = False
    found = []
    for i, (length, w) in enumerate(ins[1:], 1):
        reg = lambda shift: (w >> shift) & 0xF
        if i <= PROLOGUE:
            # add.n a1, a1, at / add a1, a1, at
            if length == 2 and w & 0xF == 0xA and reg(12) == 1 and reg(8) == 1:
                realigned = True
            if length == 3 and w & 0xF == 0 and reg(16) == 0 and w >> 20 == 8 and reg(12) == 1 and reg(8) == 1:
                realigned = True
        if not realigned:
            continue
        # l32i at, a1, imm8*4 / l32i.n at, a1, imm4*4
        if length == 3 and w & 0xF == 2 and reg(12) == 2 and reg(8) == 1 and (w >> 16) * 4 >= frame:
            found.append((w >> 16) * 4)
        if length == 2 and w & 0xF == 8 and reg(8) == 1 and reg(12) * 4 >= frame:
            found.append(reg(12) * 4)
    return sorted(set(found))


def main(path):
    elf = open(path, "rb").read()
    secs = sections(elf)
    bad = [(name, offs) for name, addr, size in functions(elf, secs)
           if (offs := misread(code_at(elf, secs, addr, size)))]
    for name, offs in bad:
        print(f"{name}: reads stack arguments (offsets {offs}) after realigning the stack")
    if bad:
        print("Keep 64-byte aligned locals (an mpsc::channel(), for one) out of these functions,")
        print("or pass them fewer arguments, so that none goes on the stack.")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
