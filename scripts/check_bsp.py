#!/usr/bin/env python3
"""Verify a GoldSrc BSP: header version, lump table, entity lump text.

Stdlib only. Run with: python3 -I check_bsp.py FILE.bsp
Exit status 0 only if version == 30 and every lump fits inside the file.
"""
import re
import struct
import sys

LUMP_NAMES = [
    "ENTITIES", "PLANES", "TEXTURES", "VERTEXES", "VISIBILITY", "NODES",
    "TEXINFO", "FACES", "LIGHTING", "CLIPNODES", "LEAVES", "MARKSURFACES",
    "EDGES", "SURFEDGES", "MODELS",
]
HEADER = struct.Struct("<i" + "ii" * 15)  # version + 15 (offset, length) pairs
ENTITY_RE = re.compile(r'"([^"]*)"\s+"([^"]*)"')


def parse_entities(text):
    """Split the entity lump into a list of dicts, one per { } block."""
    ents = []
    cur = None
    for line in text.splitlines():
        s = line.strip()
        if s == "{":
            cur = {}
        elif s == "}":
            if cur is not None:
                ents.append(cur)
            cur = None
        elif cur is not None:
            m = ENTITY_RE.search(s)
            if m:
                cur[m.group(1)] = m.group(2)
    return ents


def main(path):
    with open(path, "rb") as f:
        blob = f.read()
    if len(blob) < HEADER.size:
        print("FAIL: file too short for a BSP header (%d bytes)" % len(blob))
        return 1
    fields = HEADER.unpack_from(blob, 0)
    version = fields[0]
    lumps = [(fields[1 + 2 * i], fields[2 + 2 * i]) for i in range(15)]

    print("file: %s (%d bytes)" % (path, len(blob)))
    print("version: %d (%s)" % (version, "OK, BSP30" if version == 30 else "NOT 30"))
    bad = False
    print("lumps:")
    for i, (ofs, ln) in enumerate(lumps):
        fits = ofs >= 0 and ln >= 0 and ofs + ln <= len(blob)
        bad = bad or not fits
        print("  %2d %-12s offset=%-8d size=%-8d%s" % (
            i, LUMP_NAMES[i], ofs, ln, "" if fits else "  OUT OF RANGE"))

    ofs, ln = lumps[0]
    raw = blob[ofs:ofs + ln]
    nul = raw.find(b"\x00")
    if nul < 0:
        print("FAIL: entity lump not NUL terminated")
        bad = True
        text = raw.decode("ascii", "replace")
    else:
        text = raw[:nul].decode("ascii", "replace")
    ents = parse_entities(text)
    print("entities: %d" % len(ents))
    for n, e in enumerate(ents):
        print("  [%d] %s" % (n, e))

    classes = [e.get("classname", "?") for e in ents]
    for need in ["worldspawn", "info_player_start", "info_player_deathmatch",
                 "info_player_counterterrorist", "light"]:
        if need not in classes:
            print("FAIL: missing entity classname %s" % need)
            bad = True

    if version != 30:
        bad = True
    print("RESULT: %s" % ("PASS" if not bad else "FAIL"))
    return 0 if not bad else 1


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: check_bsp.py FILE.bsp")
    sys.exit(main(sys.argv[1]))
