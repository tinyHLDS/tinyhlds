#!/usr/bin/env python3
"""Write a WAD3 file with solid-colour 64x64 miptex textures.

The "!" prefix makes HLCSG treat a brush as water (CONTENTS_WATER).

Stdlib only. Original data: no Valve assets. Usage: make_wad.py OUT.wad
"""
import struct
import sys

TEXTURES = [
    ("TESTRED", (200, 40, 40)),
    ("TESTBLU", (40, 80, 200)),
    ("!TESTWATER", (40, 120, 200)),
]
SIZE = 64  # must be a multiple of 16


def solid_palette(rgb):
    # Entry 0 is the texture colour, the rest are a grey ramp.
    pal = [rgb] + [(i, i, i) for i in range(1, 256)]
    return b"".join(bytes(c) for c in pal)


def miptex(name, rgb):
    w = h = SIZE
    mip = []
    for level in range(4):
        lw, lh = w >> level, h >> level
        mip.append(bytes([0]) * (lw * lh))  # index 0 everywhere = solid colour
    header_len = 16 + 4 + 4 + 4 * 4  # name, width, height, 4 offsets
    off0 = header_len
    off1 = off0 + len(mip[0])
    off2 = off1 + len(mip[1])
    off3 = off2 + len(mip[2])
    body = b"".join(mip)
    palette = struct.pack("<H", 256) + solid_palette(rgb)
    raw = struct.pack("<16sII4I", name.encode("ascii"), w, h, off0, off1, off2, off3)
    return raw + body + palette


def build(out_path):
    lumps = []
    for name, rgb in TEXTURES:
        lumps.append((name, miptex(name, rgb)))

    data = bytearray()
    entries = []
    for name, blob in lumps:
        filepos = 12 + len(data)
        data += blob
        entries.append((filepos, len(blob), len(blob), 0x43, 0, name))

    infotableofs = 12 + len(data)
    directory = bytearray()
    for filepos, disksize, size, ltype, comp, name in entries:
        directory += struct.pack("<iiiBBH16s", filepos, disksize, size, ltype, comp, 0,
                                 name.encode("ascii"))

    header = struct.pack("<4sii", b"WAD3", len(entries), infotableofs)
    with open(out_path, "wb") as f:
        f.write(header + bytes(data) + bytes(directory))
    print("wrote %s (%d textures, %d bytes)" % (out_path, len(entries),
                                               12 + len(data) + len(directory)))


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: make_wad.py OUT.wad")
    build(sys.argv[1])
