#!/usr/bin/env python3
"""Makes a 336-byte ESP32 app image that only restarts back to the firmware
it was uploaded from.

An older firmware restarts only after an update was written, and one with
Bluetooth on has no memory left to take a full image through remote
support. This image is small enough to pass. The old firmware writes it and
restarts into it; its code is one instruction that jumps to itself. The
bootloader's watchdog (CONFIG_BOOTLOADER_WDT_ENABLE, 9 s, never stopped by
this image) resets the chip, and the bootloader rolls back to the old
firmware, because the image never confirmed itself
(CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE). The old firmware starts fresh:
with its BMS forgotten beforehand, without Bluetooth, and with room for the
real update.

    python3 firmware/restart-image.py restart.bin
"""

import hashlib
import struct
import sys

ENTRY = 0x4008_0000  # start of IRAM, where an app's vectors normally go
DROM = 0x3F40_0020  # the app description's usual place, as in a real image


def app_description() -> bytes:
    """esp_app_desc_t: what the old firmware's update check and the
    bootloader read from the first segment."""
    text = lambda value, size: value.encode().ljust(size, b"\0")
    desc = struct.pack("<II8x", 0xABCD5432, 0)  # magic, secure_version
    desc += text("restart-to-previous", 32)  # version
    desc += text("restart-image", 32)  # project_name
    desc += text("00:00:00", 16) + text("Jan  1 2000", 16)  # time, date
    desc += text("v5.5.5", 32)  # idf_ver
    desc += bytes(32)  # app_elf_sha256
    desc += struct.pack("<HHB3x", 0, 99, 16)  # efuse block revs, 64 KB MMU page
    return desc.ljust(256, b"\0")


def image() -> bytes:
    loop = bytes([0x06, 0xFF, 0xFF, 0x00])  # j . (and a byte to align)
    segments = [(DROM, app_description()), (ENTRY, loop)]
    # Header: magic, segments, DIO, 4 MB at 40 MHz, entry; then the extended
    # header: WP pin unused, chip ESP32, any revision up to v3.99, hash follows.
    out = bytearray(struct.pack("<BBBBI", 0xE9, len(segments), 0x02, 0x20, ENTRY))
    out += struct.pack("<B3sHBHHIB", 0xEE, bytes(3), 0, 0, 0, 399, 0, 1)
    checksum = 0xEF
    for address, data in segments:
        out += struct.pack("<II", address, len(data)) + data
        for byte in data:
            checksum ^= byte
    while len(out) % 16 != 15:
        out.append(0)
    out.append(checksum)
    return bytes(out + hashlib.sha256(out).digest())


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    with open(sys.argv[1], "wb") as file:
        file.write(image())
