#!/usr/bin/env python3
"""Write the two test maps (Valve 220 format) from original geometry.

Stdlib only. Usage: make_testmaps.py OUT_DIR WAD_NAME

  testroom.map  sealed 512x512x256 room with a 64-unit box (axis-aligned planes)
  wedge.map     the same shell with a 45-degree wedge (non-axis planes)
  watertest.map the shell with a pool sunk in the floor, filled with water
  laddertest.map the shell with a ledge, and brush entities: a func_ladder
                against the north wall, a func_wall, a func_water pool and a
                func_door turned by its angles
  training_round2.map a small room with button, damage and buy-zone brushes;
                its entity lump is the one-player training trace's fixture

Brushes are convex: each face is a polygon, and its outward side is found from
the brush centre, so the winding does not need to be right by hand.
"""
import os
import sys

def sub(a, b):
    return (a[0] - b[0], a[1] - b[1], a[2] - b[2])


def cross(a, b):
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def dot(a, b):
    return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]


def box_polys(lo, hi):
    """Six quads of an axis-aligned box, as lists of 3 corners each."""
    x0, y0, z0 = lo
    x1, y1, z1 = hi
    c = {
        "000": (x0, y0, z0), "100": (x1, y0, z0), "010": (x0, y1, z0), "110": (x1, y1, z0),
        "001": (x0, y0, z1), "101": (x1, y0, z1), "011": (x0, y1, z1), "111": (x1, y1, z1),
    }
    quads = [
        ["000", "010", "110", "100"], ["001", "101", "111", "011"],
        ["000", "100", "101", "001"], ["010", "011", "111", "110"],
        ["000", "001", "011", "010"], ["100", "110", "111", "101"],
    ]
    return [[c[k] for k in q] for q in quads]


def face_line(poly, tex, centre):
    """One Valve 220 face line for a convex polygon, wound so the normal is outward."""
    p0, p1, p2 = poly[0], poly[1], poly[2]
    mid = tuple(sum(p[i] for p in poly) / len(poly) for i in range(3))
    n = cross(sub(p0, p1), sub(p2, p1))
    if dot(n, sub(mid, centre)) < 0:
        p0, p2 = p2, p0
    # Texture axes: fixed per face orientation, scale 1, no offset.
    nx, ny, nz = cross(sub(p1, p0), sub(p2, p0))
    if abs(nz) >= abs(nx) and abs(nz) >= abs(ny):
        u, v = (1, 0, 0), (0, -1, 0)
    elif abs(nx) >= abs(ny):
        u, v = (0, 1, 0), (0, 0, -1)
    else:
        u, v = (1, 0, 0), (0, 0, -1)
    fmt = "( %d %d %d )"
    return "%s %s %s %s [ %d %d %d 0 ] [ %d %d %d 0 ] 0 1 1" % (
        fmt % p0, fmt % p1, fmt % p2, tex, *u, *v)


def brush(name, polys, tex, lines, index):
    centre = tuple(sum(p[i] for poly in polys for p in poly) / sum(len(q) for q in polys) for i in range(3))
    lines.append("// brush %d %s" % (index, name))
    lines.append("{")
    for poly in polys:
        lines.append(face_line(poly, tex, centre))
    lines.append("}")


def wedge_polys(x0, x1, y0, y1, z0, height):
    """A triangular prism rising from (x0, z0) to (x1, z0 + height) along x."""
    a = (x0, y0, z0)
    b = (x1, y0, z0)
    c = (x1, y0, z0 + height)
    d = (x0, y1, z0)
    e = (x1, y1, z0)
    f = (x1, y1, z0 + height)
    return [
        [a, b, e, d],        # bottom
        [b, c, f, e],        # vertical back
        [a, d, f, c],        # slope
        [a, c, b],           # front (y0)
        [d, e, f],           # back (y1)
    ]


def build(out_dir, wad_name):
    # The room's ceiling and walls, and its floor: a slab from z=-16 to 0.
    walls = [
        ("ceiling", (-272, -272, 256), (272, 272, 272), "TESTBLU"),
        ("wall_w", (-272, -272, 0), (-256, 272, 256), "TESTRED"),
        ("wall_e", (256, -272, 0), (272, 272, 256), "TESTRED"),
        ("wall_s", (-256, -272, 0), (256, -256, 256), "TESTRED"),
        ("wall_n", (-256, 256, 0), (256, 272, 256), "TESTRED"),
    ]
    floor = [("floor", (-272, -272, -16), (272, 272, 0), "TESTBLU")]
    # watertest: the floor has a pool sunk in it, x and y in [-128, 128], down
    # to z=-80 on a solid base. The rim (the four blocks around it) is 0 high,
    # so the water line at z=-16 leaves a 16-unit lip to climb out over. The
    # water brush fills the pool to z=-16; "!" makes it CONTENTS_WATER.
    pool = [
        ("pool_base", (-272, -272, -96), (272, 272, -80), "TESTBLU"),
        ("rim_w", (-272, -272, -80), (-128, 272, 0), "TESTBLU"),
        ("rim_e", (128, -272, -80), (272, 272, 0), "TESTBLU"),
        ("rim_s", (-128, -272, -80), (128, -128, 0), "TESTBLU"),
        ("rim_n", (-128, 128, -80), (128, 272, 0), "TESTBLU"),
    ]
    shell = {
        "testroom": floor + walls,
        "wedge": floor + walls,
        "watertest": pool + walls,
        "laddertest": floor + walls,
        "training_round2": floor + walls,
    }
    variants = {
        "testroom": [("centre_box", box_polys((-32, -32, 0), (32, 32, 64)), "TESTBLU")],
        "wedge": [("wedge", wedge_polys(-160, 0, -96, 96, 0, 128), "TESTRED")],
        "watertest": [("pool_water", box_polys((-128, -128, -80), (128, 128, -16)), "!TESTWATER")],
        # laddertest: the ledge is world geometry, so the ladder climbs onto it.
        "laddertest": [("ledge", box_polys((-64, 160, 0), (64, 240, 128)), "TESTBLU")],
        "training_round2": [],
    }
    # Brush entities, each its own submodel (*N). Keys are the ones the physent
    # list reads: "skin" sets a func_door's contents (the func_water skin, -3).
    # "angles" turns a SOLID_BSP brush; a func_wall would have its angles zeroed
    # at spawn, so the turned brush is a func_door.
    brush_entities = {
        "laddertest": [
            ("func_ladder", [], [("ladder", box_polys((-64, 240, 0), (64, 256, 160)), "TESTRED")]),
            ("func_wall", [], [("block", box_polys((96, -32, 0), (160, 32, 64)), "TESTBLU")]),
            ("func_water", [("skin", "-3")], [("pool", box_polys((-160, -96, 0), (-96, -32, 64)), "!TESTWATER")]),
            ("func_door", [("angles", "0 45 0")], [("turned", box_polys((-32, -160, 0), (32, -128, 96)), "TESTRED")]),
        ],
        # These four submodels are assigned their gameplay classes by training_round2.ent.
        # Their separate bounds let a one-slot trace enter a buy zone, kill a hostage with
        # world damage, and end with the player's reload-only trigger without sharing a brush.
        "training_round2": [
            ("func_button", [], [("button", box_polys((-40, 40, 0), (40, 88, 64)), "TESTBLU")]),
            ("trigger_hurt", [], [("player_hurt", box_polys((-216, -216, 0), (-152, -152, 72)), "TESTRED")]),
            ("func_buyzone", [], [("buy", box_polys((112, 112, 0), (208, 208, 72)), "TESTBLU")]),
            ("trigger_hurt", [], [("hostage_hurt", box_polys((128, -208, 0), (208, -128, 72)), "TESTRED")]),
        ],
    }
    entities = [
        ("info_player_start", "-128 128 32"),
        ("info_player_deathmatch", "128 -128 32"),
        ("info_player_counterterrorist", "-128 -128 32"),
        ("light", "0 0 200"),
    ]
    for name, extra in variants.items():
        lines = [
            "{",
            '"classname" "worldspawn"',
            '"message" "tinyhlds %s (original, no Valve assets)"' % name,
            '"wad" "%s"' % wad_name,
            '"mapversion" "220"',
        ]
        index = 0
        for sname, lo, hi, tex in shell[name]:
            index += 1
            brush(sname, box_polys(lo, hi), tex, lines, index)
        for bname, polys, tex in extra:
            index += 1
            brush(bname, polys, tex, lines, index)
        lines.append("}")
        for classname, keys, brushes in brush_entities.get(name, []):
            lines.append("{")
            lines.append('"classname" "%s"' % classname)
            for key, value in keys:
                lines.append('"%s" "%s"' % (key, value))
            for bname, polys, tex in brushes:
                index += 1
                brush(bname, polys, tex, lines, index)
            lines.append("}")
        for classname, origin in entities:
            lines.append("{")
            lines.append('"classname" "%s"' % classname)
            lines.append('"origin" "%s"' % origin)
            if classname == "light":
                lines.append('"_light" "255 255 255 300"')
            lines.append("}")
        path = os.path.join(out_dir, name + ".map")
        with open(path, "w") as f:
            f.write("\n".join(lines) + "\n")
        print("wrote %s" % path)


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit("usage: make_testmaps.py OUT_DIR WAD_NAME")
    build(sys.argv[1], sys.argv[2])
