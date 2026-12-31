//! BSP30 file layout: the 15 lumps, decoded and checked once in `Bsp::parse`.
//!
//! The parse checks every index that a later trace, point query or visibility
//! lookup follows, so those paths never see a bad index. Malformed input gives
//! a `BspError`; nothing here panics on file contents.

use crate::entities::{parse_entities, Entity};
use crate::error::BspError;
use crate::hull::{FilledBox, Hull};
use crate::vis;
use std::sync::OnceLock;

/// `HLBSP_VERSION`, the BSP version of GoldSrc maps.
pub const BSP_VERSION: i32 = 30;
/// `Q1BSP_VERSION`. The engine reads such a map like one of version 30.
const Q1BSP_VERSION: i32 = 29;

/// Number of lumps in the header.
pub const LUMP_COUNT: usize = 15;

/// Hull trees deeper than this are rejected at load. Real maps stay well below
/// it; the limit keeps the recursive trace inside a small stack.
pub const MAX_TREE_DEPTH: usize = 1024;

const HEADER_LEN: usize = 4 + 8 * LUMP_COUNT;
const LUMP_NAMES: [&str; LUMP_COUNT] = [
    "ENTITIES",
    "PLANES",
    "TEXTURES",
    "VERTEXES",
    "VISIBILITY",
    "NODES",
    "TEXINFO",
    "FACES",
    "LIGHTING",
    "CLIPNODES",
    "LEAVES",
    "MARKSURFACES",
    "EDGES",
    "SURFEDGES",
    "MODELS",
];

/// Lump indices in the header table (bspfile.h order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
enum Lump {
    Entities = 0,
    Planes = 1,
    Textures = 2,
    Vertexes = 3,
    Visibility = 4,
    Nodes = 5,
    Texinfo = 6,
    Faces = 7,
    Lighting = 8,
    Clipnodes = 9,
    Leaves = 10,
    Marksurfaces = 11,
    Edges = 12,
    Surfedges = 13,
    Models = 14,
}

// Record sizes in bytes.
const PLANE_RECORD: usize = 20;
const VERTEX_RECORD: usize = 12;
const NODE_RECORD: usize = 24;
const TEXINFO_RECORD: usize = 40;
const FACE_RECORD: usize = 20;
const CLIPNODE_RECORD: usize = 8;
const LEAF_RECORD: usize = 28;
const MARK_RECORD: usize = 2;
const EDGE_RECORD: usize = 4;
const SURFEDGE_RECORD: usize = 4;
const MODEL_RECORD: usize = 64;
const MIPTEX_HEADER: usize = 40;

/// A map plane: `normal . x = dist`. `kind` is the plane type (0..=2 axial,
/// 3..=5 general), which selects the fast path for the dot product.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane {
    pub normal: [f32; 3],
    pub dist: f32,
    pub kind: u8,
}

/// A clip node. Children are node indices when >= 0, otherwise contents codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clipnode {
    pub plane: u32,
    pub children: [i32; 2],
}

/// A BSP tree node (render tree). Children use the same encoding as `Clipnode`
/// except that a negative child is `-1 - leaf_index`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Node {
    pub plane: u32,
    pub children: [i32; 2],
    pub mins: [i16; 3],
    pub maxs: [i16; 3],
    pub first_face: u16,
    pub num_faces: u16,
}

/// A BSP leaf. `vis_offset` is `None` when the leaf has no visibility row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Leaf {
    pub contents: i32,
    pub vis_offset: Option<usize>,
    pub mins: [i16; 3],
    pub maxs: [i16; 3],
    /// Not checked against the list, as the faces of a submodel.
    pub first_marksurface: u16,
    pub num_marksurfaces: u16,
    pub ambient: [u8; 4],
}

/// A rendered face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Face {
    pub plane: u16,
    pub side: u16,
    pub first_edge: i32,
    pub num_edges: u16,
    pub texinfo: u16,
    pub styles: [u8; 4],
    pub light_offset: i32,
}

/// Texture projection for a face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TexInfo {
    pub s_vecs: [f32; 4],
    pub t_vecs: [f32; 4],
    pub miptex: i32,
    pub flags: i32,
}

/// Header of one embedded miptex. Pixel data is not decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MipTex {
    /// Shared, so that a trace that names the texture copies no text.
    pub name: std::sync::Arc<str>,
    pub width: u32,
    pub height: u32,
    /// The pixels are in one of the map's wads (`offsets[0]` is 0).
    pub in_wad: bool,
}

/// A submodel. Model 0 is the world; its `headnode` gives the root of each hull. The bounds
/// are one unit larger on each side than the map file's, as the engine keeps them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Model {
    pub mins: [f32; 3],
    pub maxs: [f32; 3],
    pub origin: [f32; 3],
    pub headnode: [i32; 4],
    pub visleafs: i32,
    /// Only a client draws the faces, so these two are not checked against the list of faces.
    pub first_face: i32,
    pub num_faces: i32,
}

/// A parsed, checked BSP30 map.
#[derive(Debug)]
pub struct Bsp {
    pub entities: Vec<Entity>,
    pub planes: Vec<Plane>,
    pub textures: Vec<Option<MipTex>>,
    pub vertices: Vec<[f32; 3]>,
    pub edges: Vec<[u16; 2]>,
    pub surfedges: Vec<i32>,
    pub texinfo: Vec<TexInfo>,
    pub faces: Vec<Face>,
    pub lighting: Vec<u8>,
    pub marksurfaces: Vec<u16>,
    pub nodes: Vec<Node>,
    pub leaves: Vec<Leaf>,
    pub visdata: Vec<u8>,
    pub models: Vec<Model>,
    /// Clip nodes for hulls 1..=3.
    pub clipnodes: Vec<Clipnode>,
    /// Hull 0 clip nodes, built from the render tree (Mod_MakeHull0).
    pub hull0: Vec<Clipnode>,
    /// `filled_box` per model and hull.
    filled: Vec<[FilledBox; 4]>,
    tables: OnceLock<Result<vis::Tables, BspError>>,
}

fn le_i32(r: &[u8], at: usize) -> i32 {
    i32::from_le_bytes([r[at], r[at + 1], r[at + 2], r[at + 3]])
}

fn le_u32(r: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([r[at], r[at + 1], r[at + 2], r[at + 3]])
}

fn le_i16(r: &[u8], at: usize) -> i16 {
    i16::from_le_bytes([r[at], r[at + 1]])
}

fn le_u16(r: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([r[at], r[at + 1]])
}

fn le_f32(r: &[u8], at: usize) -> f32 {
    f32::from_bits(le_u32(r, at))
}

fn f32x3(r: &[u8], at: usize) -> [f32; 3] {
    [le_f32(r, at), le_f32(r, at + 4), le_f32(r, at + 8)]
}

fn i16x3(r: &[u8], at: usize) -> [i16; 3] {
    [le_i16(r, at), le_i16(r, at + 2), le_i16(r, at + 4)]
}

/// Checks that `index` is in `0..limit` and returns it as `usize`.
fn index(what: &'static str, index: i64, limit: usize) -> Result<usize, BspError> {
    match usize::try_from(index) {
        Ok(i) if i < limit => Ok(i),
        _ => Err(BspError::Ref { what, index, limit }),
    }
}

/// Checks that the range `first..first + count` lies inside a table of `limit`.
fn range(what: &'static str, first: i64, count: i64, limit: usize) -> Result<(), BspError> {
    let end = first.checked_add(count).unwrap_or(i64::MAX);
    if first < 0 || count < 0 || end > limit as i64 {
        return Err(BspError::Ref {
            what,
            index: end,
            limit,
        });
    }
    Ok(())
}

/// Decodes a lump's records. Returns the lump bytes after the bounds and size checks.
fn lump_bytes<'a>(
    file: &'a [u8],
    table: &[(i32, i32); LUMP_COUNT],
    lump: Lump,
    record: usize,
) -> Result<&'a [u8], BspError> {
    let (ofs, len) = table[lump as usize];
    let name = LUMP_NAMES[lump as usize];
    let bad_range = || BspError::LumpRange {
        lump: name,
        offset: i64::from(ofs),
        len: i64::from(len),
        file_len: file.len(),
    };
    if ofs < 0 || len < 0 {
        return Err(bad_range());
    }
    let start = ofs as usize;
    let end = start.checked_add(len as usize).ok_or_else(bad_range)?;
    let bytes = file.get(start..end).ok_or_else(bad_range)?;
    if record > 0 && bytes.len() % record != 0 {
        return Err(BspError::LumpSize {
            lump: name,
            len: bytes.len(),
            record,
        });
    }
    Ok(bytes)
}

impl Bsp {
    /// The entity text of a BSP30 file, up to its first NUL byte.
    pub fn entity_text(file: &[u8]) -> Result<&[u8], BspError> {
        if file.len() < HEADER_LEN {
            return Err(BspError::Truncated { len: file.len() });
        }
        let at = 4 + 8 * Lump::Entities as usize;
        let mut table = [(0i32, 0i32); LUMP_COUNT];
        table[Lump::Entities as usize] = (le_i32(file, at), le_i32(file, at + 4));
        let text = lump_bytes(file, &table, Lump::Entities, 1)?;
        let end = text.iter().position(|b| *b == 0).unwrap_or(text.len());
        Ok(&text[..end])
    }

    /// Parses and checks a file of version 29 or 30. Malformed input returns an error, also where
    /// the original would read outside its memory.
    ///
    /// These lumps are copied as they are.
    pub fn parse(file: &[u8]) -> Result<Bsp, BspError> {
        Self::parse_layout(file, false)
    }

    /// `parse`, for the game folder `bshift` when `bshift` is set: its maps have the entity
    /// lump and the plane lump in each other's places.
    pub fn parse_layout(file: &[u8], bshift: bool) -> Result<Bsp, BspError> {
        if file.len() < HEADER_LEN {
            return Err(BspError::Truncated { len: file.len() });
        }
        let version = le_i32(file, 0);
        if version != Q1BSP_VERSION && version != BSP_VERSION {
            return Err(BspError::Version { found: version });
        }
        let mut table = [(0i32, 0i32); LUMP_COUNT];
        for (i, slot) in table.iter_mut().enumerate() {
            *slot = (le_i32(file, 4 + 8 * i), le_i32(file, 8 + 8 * i));
        }
        if bshift {
            table.swap(Lump::Entities as usize, Lump::Planes as usize);
        }

        let planes = decode_planes(lump_bytes(file, &table, Lump::Planes, PLANE_RECORD)?)?;
        let vertices = lump_bytes(file, &table, Lump::Vertexes, VERTEX_RECORD)?
            .as_chunks::<VERTEX_RECORD>()
            .0
            .iter()
            .map(|r| f32x3(r, 0))
            .collect::<Vec<_>>();
        let edges = lump_bytes(file, &table, Lump::Edges, EDGE_RECORD)?
            .as_chunks::<EDGE_RECORD>()
            .0
            .iter()
            .map(|r| [le_u16(r, 0), le_u16(r, 2)])
            .collect::<Vec<_>>();
        for e in &edges {
            for v in e {
                index("edge vertex", i64::from(*v), vertices.len())?;
            }
        }
        let surfedges = lump_bytes(file, &table, Lump::Surfedges, SURFEDGE_RECORD)?
            .as_chunks::<SURFEDGE_RECORD>()
            .0
            .iter()
            .map(|r| le_i32(r, 0))
            .collect::<Vec<_>>();
        for s in &surfedges {
            index("surfedge edge", i64::from(s.unsigned_abs()), edges.len())?;
        }
        let miptexes = lump_bytes(file, &table, Lump::Textures, 1)?;
        let textures = decode_textures(miptexes)?;
        let texinfo = decode_texinfo(
            lump_bytes(file, &table, Lump::Texinfo, TEXINFO_RECORD)?,
            (!miptexes.is_empty()).then_some(&textures),
        );
        for t in &texinfo {
            if t.miptex >= 0 {
                index("texinfo miptex", i64::from(t.miptex), textures.len())?;
            } else if t.miptex != -1 {
                return Err(BspError::Ref {
                    what: "texinfo miptex",
                    index: i64::from(t.miptex),
                    limit: textures.len(),
                });
            }
        }
        let faces = decode_faces(lump_bytes(file, &table, Lump::Faces, FACE_RECORD)?);
        for f in &faces {
            index("face plane", i64::from(f.plane), planes.len())?;
            index("face texinfo", i64::from(f.texinfo), texinfo.len())?;
            range(
                "face edges",
                i64::from(f.first_edge),
                i64::from(f.num_edges),
                surfedges.len(),
            )?;
        }
        let lighting = lump_bytes(file, &table, Lump::Lighting, 1)?.to_vec();
        let marksurfaces = lump_bytes(file, &table, Lump::Marksurfaces, MARK_RECORD)?
            .as_chunks::<MARK_RECORD>()
            .0
            .iter()
            .map(|r| le_u16(r, 0))
            .collect::<Vec<_>>();
        for m in &marksurfaces {
            index("marksurface face", i64::from(*m), faces.len())?;
        }
        let visdata = lump_bytes(file, &table, Lump::Visibility, 1)?.to_vec();

        let leaves = decode_leaves(
            lump_bytes(file, &table, Lump::Leaves, LEAF_RECORD)?,
            !visdata.is_empty(),
        )?;
        for l in &leaves {
            if let Some(ofs) = l.vis_offset {
                index("leaf visofs", ofs as i64, visdata.len())?;
            }
        }
        let nodes = decode_nodes(lump_bytes(file, &table, Lump::Nodes, NODE_RECORD)?);
        for n in &nodes {
            index("node plane", i64::from(n.plane), planes.len())?;
            range(
                "node faces",
                i64::from(n.first_face),
                i64::from(n.num_faces),
                faces.len(),
            )?;
            for c in n.children {
                child_ref("node child", c, nodes.len(), leaves.len())?;
            }
        }
        let clipnodes =
            decode_clipnodes(lump_bytes(file, &table, Lump::Clipnodes, CLIPNODE_RECORD)?);
        for c in &clipnodes {
            index("clipnode plane", i64::from(c.plane), planes.len())?;
            for child in c.children {
                if child >= 0 {
                    index("clipnode child", i64::from(child), clipnodes.len())?;
                }
            }
        }
        let models = decode_models(lump_bytes(file, &table, Lump::Models, MODEL_RECORD)?);
        if models.is_empty() {
            return Err(BspError::Ref {
                what: "model",
                index: 0,
                limit: 0,
            });
        }
        let hull0 = make_hull0(&nodes, &leaves);

        let entities = parse_entities(lump_bytes(file, &table, Lump::Entities, 1)?)?;

        let mut bsp = Bsp {
            entities,
            planes,
            textures,
            vertices,
            edges,
            surfedges,
            texinfo,
            faces,
            lighting,
            marksurfaces,
            nodes,
            leaves,
            visdata,
            models,
            clipnodes,
            hull0,
            filled: Vec::new(),
            tables: OnceLock::new(),
        };
        bsp.check_hull_trees()?;
        bsp.filled = (0..bsp.models.len())
            .map(|model| {
                [0, 1, 2, 3].map(|hull| bsp.hull(model, hull).expect("four hulls").filled_box())
            })
            .collect();
        Ok(bsp)
    }

    /// A box around what is not empty space in the hull `hull` (0..=3) of submodel `model`,
    /// in the model's frame. A trace more than a unit outside it hits nothing.
    pub fn filled_box(&self, model: usize, hull: usize) -> FilledBox {
        self.filled[model][hull]
    }

    /// The hull `hull` (0..=3) of submodel `model`, or `None` if either index is unknown.
    pub fn hull(&self, model: usize, hull: usize) -> Option<Hull<'_>> {
        let m = self.models.get(model)?;
        let nodes: &[Clipnode] = match hull {
            0 => &self.hull0,
            1..=3 => &self.clipnodes,
            _ => return None,
        };
        Some(Hull::new(&self.planes, nodes, m.headnode[hull]))
    }

    /// Checks every root and child of the four hull trees (the checks that
    /// keep `Hull::trace` from looping or indexing out of range).
    fn check_hull_trees(&self) -> Result<(), BspError> {
        let trees: [&[Clipnode]; 4] = [
            &self.hull0,
            &self.clipnodes,
            &self.clipnodes,
            &self.clipnodes,
        ];
        for (hull, nodes) in trees.iter().enumerate() {
            for m in &self.models {
                let root = m.headnode[hull];
                if root >= 0 {
                    index("hull root", i64::from(root), nodes.len())?;
                }
            }
            check_tree(nodes, hull, self.models.iter().map(|m| m.headnode[hull]))?;
        }
        Ok(())
    }

    /// (without entities).
    pub fn world_point_contents(&self, p: [f32; 3]) -> i32 {
        let hull = match self.hull(0, 0) {
            Some(h) => h,
            None => return crate::hull::CONTENTS_EMPTY,
        };
        let cont = hull.point_contents(p);
        if (crate::hull::CONTENTS_CURRENT_DOWN..=crate::hull::CONTENTS_CURRENT_0).contains(&cont) {
            return crate::hull::CONTENTS_WATER;
        }
        cont
    }

    /// The world's `numleafs`: `visleafs` of submodel 0 (set for the world by
    /// Mod_LoadBrushModel_internal). The leaf lump may hold more leaves than this; PVS and PAS rows
    /// are sized by this count.
    pub fn vis_leaves(&self) -> usize {
        self.models
            .first()
            .map_or(0, |m| m.visleafs.max(0) as usize)
    }

    /// Bytes in one PVS or PAS row: `(numleafs + 7) / 8`.
    pub fn pvs_row_len(&self) -> usize {
        self.vis_leaves().div_ceil(8)
    }

    /// Leaf 0 and leaves with no
    /// visibility data see everything. Rows hold `(numleafs + 7) / 8` bytes.
    pub fn leaf_pvs(&self, leaf: usize) -> Result<Vec<u8>, BspError> {
        let mut out = vec![0u8; self.vis_leaves().div_ceil(8)];
        self.leaf_pvs_into(leaf, &mut out)?;
        Ok(out)
    }

    /// `leaf_pvs` into the caller's buffer, which must hold a row of `(numleafs + 7) / 8`
    /// bytes. Does not allocate: a multicast reads its source row through it.
    pub fn leaf_pvs_into(&self, leaf: usize, out: &mut [u8]) -> Result<(), BspError> {
        let leaves = self.leaves.len();
        if leaf >= leaves {
            return Err(BspError::Ref {
                what: "leaf",
                index: leaf as i64,
                limit: leaves,
            });
        }
        let rows = self.vis_leaves().div_ceil(8);
        if out.len() < rows {
            return Err(BspError::Ref {
                what: "pvs row buffer",
                index: rows as i64,
                limit: out.len(),
            });
        }
        if leaf == 0 {
            out[..rows].fill(0xFF);
            return Ok(());
        }
        vis::decompress_leaf_into(self, leaf, &mut out[..rows])
    }

    /// Potentially audible set row of `leaf`. The table is built on first use and then shared. Rows
    /// hold `(numleafs + 7) / 8` bytes; there are `numleafs + 1` rows (CM_CalcPAS). The original
    /// returns the all-visible row while no PAS is built, which happens only with `maxplayers 1`:
    /// there SV_ValidClientMulticast returns before it asks, and the fat PAS goes to no caller.
    pub fn leaf_pas(&self, leaf: usize) -> Result<&[u8], BspError> {
        let numleafs = self.vis_leaves();
        let rows = numleafs.div_ceil(8);
        if leaf > numleafs {
            return Err(BspError::Ref {
                what: "leaf",
                index: leaf as i64,
                limit: numleafs + 1,
            });
        }
        let t = self.tables()?;
        Ok(&t.pas[leaf * t.stride..leaf * t.stride + rows])
    }

    /// Row `leaf` of the PVS table that CM_CalcPAS decompressed, `gPVSRowBytes` bytes with the
    /// rounding bytes zero. Unlike `leaf_pvs` (Mod_LeafPVS), leaf 0 gets the row its own visibility
    /// data gives. The original returns the all-visible row while no table is built, which happens
    /// only with `maxplayers 1`, where Mod_LeafPVS does not call it and SV_ValidClientMulticast
    /// returns before it.
    pub fn leaf_pvs_row(&self, leaf: usize) -> Result<&[u8], BspError> {
        let t = self.tables()?;
        // CM_CalcPAS builds numleafs + 1 rows.
        let count = self.vis_leaves() + 1;
        if leaf >= count {
            return Err(BspError::Ref {
                what: "leaf",
                index: leaf as i64,
                limit: count,
            });
        }
        Ok(&t.pvs[leaf * t.stride..][..t.stride])
    }

    /// Builds the PVS and PAS matrices now, not on first use. The map load calls this, as
    /// SV_SpawnServer does.
    pub fn calc_pas(&self) -> Result<(), BspError> {
        self.tables().map(|_| ())
    }

    /// The PVS and PAS matrices (CM_CalcPAS), built on first use. Row `i` is at
    /// `i * stride`. Shared with the fat-set functions in `pvs`.
    pub(crate) fn tables(&self) -> Result<&vis::Tables, BspError> {
        match self.tables.get_or_init(|| vis::calc_pas(self)) {
            Ok(t) => Ok(t),
            Err(e) => Err(e.clone()),
        }
    }
}

fn child_ref(what: &'static str, c: i32, nodes: usize, leaves: usize) -> Result<(), BspError> {
    if c >= 0 {
        index(what, i64::from(c), nodes)?;
    } else {
        index("node leaf", -1 - i64::from(c), leaves)?;
    }
    Ok(())
}

/// Hull 0 clip nodes are the render
/// nodes, with each leaf child replaced by that leaf's contents.
/// Child indices were checked by `child_ref` before this runs.
fn make_hull0(nodes: &[Node], leaves: &[Leaf]) -> Vec<Clipnode> {
    let child = |c: i32| -> i32 {
        if c >= 0 {
            c
        } else {
            leaves
                .get((-1 - c) as usize)
                .map_or(crate::hull::CONTENTS_SOLID, |l| l.contents)
        }
    };
    nodes
        .iter()
        .map(|n| Clipnode {
            plane: n.plane,
            children: [child(n.children[0]), child(n.children[1])],
        })
        .collect()
}

/// `box_on_plane_side` reads the sign bits from the normal. A type that no map tool writes is an
/// error here.
fn decode_planes(lump: &[u8]) -> Result<Vec<Plane>, BspError> {
    let mut out = Vec::with_capacity(lump.len() / PLANE_RECORD);
    for (i, r) in lump.as_chunks::<PLANE_RECORD>().0.iter().enumerate() {
        let kind = le_i32(r, 16);
        let kind = u8::try_from(kind)
            .ok()
            .filter(|k| *k <= 5)
            .ok_or(BspError::PlaneType { plane: i, kind })?;
        out.push(Plane {
            normal: f32x3(r, 0),
            dist: le_f32(r, 12),
            kind,
        });
    }
    Ok(out)
}

/// `textures` is None without a texture lump: then every face has the placeholder texture. A
/// texinfo with the placeholder has no flags. The level of detail (`mipadjust`) is for a renderer.
/// A texture number past the table stops the original; [`Bsp::parse`] returns an error for it.
fn decode_texinfo(lump: &[u8], textures: Option<&Vec<Option<MipTex>>>) -> Vec<TexInfo> {
    let missing = |miptex: i32| {
        let texture = usize::try_from(miptex).ok().zip(textures);
        texture.is_none_or(|(i, all)| all.get(i).is_none_or(Option::is_none))
    };
    lump.as_chunks::<TEXINFO_RECORD>()
        .0
        .iter()
        .map(|r| TexInfo {
            s_vecs: [le_f32(r, 0), le_f32(r, 4), le_f32(r, 8), le_f32(r, 12)],
            t_vecs: [le_f32(r, 16), le_f32(r, 20), le_f32(r, 24), le_f32(r, 28)],
            miptex: textures.map_or(-1, |_| le_i32(r, 32)),
            flags: if missing(le_i32(r, 32)) {
                0
            } else {
                le_i32(r, 36)
            },
        })
        .collect()
}

/// (directory and miptex headers only).
fn decode_textures(lump: &[u8]) -> Result<Vec<Option<MipTex>>, BspError> {
    if lump.is_empty() {
        return Ok(Vec::new());
    }
    if lump.len() < 4 {
        return Err(BspError::Ref {
            what: "miptex count",
            index: lump.len() as i64,
            limit: 4,
        });
    }
    let count = le_i32(lump, 0);
    let count = usize::try_from(count).map_err(|_| BspError::Ref {
        what: "miptex count",
        index: i64::from(count),
        limit: 0,
    })?;
    let dir_end = 4 + 4 * count;
    if dir_end > lump.len() {
        return Err(BspError::Ref {
            what: "miptex directory",
            index: dir_end as i64,
            limit: lump.len(),
        });
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let ofs = le_i32(lump, 4 + 4 * i);
        if ofs == -1 {
            out.push(None);
            continue;
        }
        let at = usize::try_from(ofs).map_err(|_| BspError::Ref {
            what: "miptex offset",
            index: i64::from(ofs),
            limit: lump.len(),
        })?;
        let end = at.saturating_add(MIPTEX_HEADER);
        if end > lump.len() {
            return Err(BspError::Ref {
                what: "miptex offset",
                index: at as i64,
                limit: lump.len(),
            });
        }
        let name_bytes = &lump[at..at + 16];
        let nul = name_bytes.iter().position(|b| *b == 0).unwrap_or(16);
        out.push(Some(MipTex {
            name: gs_proto::text::decode(&name_bytes[..nul]).into(),
            width: le_u32(lump, at + 16),
            height: le_u32(lump, at + 20),
            in_wad: le_u32(lump, at + 24) == 0,
        }));
    }
    Ok(out)
}

/// The box and the size of the texture follow in `surface_extents` of the engine. The original
/// reads the numbers of the plane, the edges and the texinfo as signed.
fn decode_faces(lump: &[u8]) -> Vec<Face> {
    lump.as_chunks::<FACE_RECORD>()
        .0
        .iter()
        .map(|r| Face {
            plane: le_u16(r, 0),
            side: le_u16(r, 2),
            first_edge: le_i32(r, 4),
            num_edges: le_u16(r, 8),
            texinfo: le_u16(r, 10),
            styles: [r[12], r[13], r[14], r[15]],
            light_offset: le_i32(r, 16),
        })
        .collect()
}

/// The box of a leaf is for a renderer.
fn decode_leaves(lump: &[u8], has_vis: bool) -> Result<Vec<Leaf>, BspError> {
    lump.as_chunks::<LEAF_RECORD>()
        .0
        .iter()
        .map(|r| {
            let vis = le_i32(r, 4);
            // -1 means "no visibility row"; any other negative is malformed.
            let vis_offset = match vis {
                -1 => None,
                // The original adds the offset to a null pointer.
                0 if !has_vis => None,
                v if v < 0 => {
                    return Err(BspError::Ref {
                        what: "leaf visofs",
                        index: i64::from(v),
                        limit: 0,
                    })
                }
                v => Some(v as usize),
            };
            Ok(Leaf {
                contents: le_i32(r, 0),
                vis_offset,
                mins: i16x3(r, 8),
                maxs: i16x3(r, 14),
                first_marksurface: le_u16(r, 20),
                num_marksurfaces: le_u16(r, 22),
                ambient: [r[24], r[25], r[26], r[27]],
            })
        })
        .collect()
}

/// The box of a node is for a renderer.
fn decode_nodes(lump: &[u8]) -> Vec<Node> {
    lump.as_chunks::<NODE_RECORD>()
        .0
        .iter()
        .map(|r| Node {
            plane: le_u32(r, 0),
            children: [i32::from(le_i16(r, 4)), i32::from(le_i16(r, 6))],
            mins: i16x3(r, 8),
            maxs: i16x3(r, 14),
            first_face: le_u16(r, 20),
            num_faces: le_u16(r, 22),
        })
        .collect()
}

/// The boxes of the hulls are in `hull_for_bsp`, next to the choice of the hull.
fn decode_clipnodes(lump: &[u8]) -> Vec<Clipnode> {
    lump.as_chunks::<CLIPNODE_RECORD>()
        .0
        .iter()
        .map(|r| Clipnode {
            plane: le_u32(r, 0),
            children: [i32::from(le_i16(r, 4)), i32::from(le_i16(r, 6))],
        })
        .collect()
}

/// The bounds are spread by a pixel on each side.
fn decode_models(lump: &[u8]) -> Vec<Model> {
    lump.as_chunks::<MODEL_RECORD>()
        .0
        .iter()
        .map(|r| Model {
            mins: f32x3(r, 0).map(|v| v - 1.0),
            maxs: f32x3(r, 12).map(|v| v + 1.0),
            origin: f32x3(r, 24),
            headnode: [le_i32(r, 36), le_i32(r, 40), le_i32(r, 44), le_i32(r, 48)],
            visleafs: le_i32(r, 52),
            first_face: le_i32(r, 56),
            num_faces: le_i32(r, 60),
        })
        .collect()
}

/// Checks that the trees under `roots` are acyclic and no deeper than
/// `MAX_TREE_DEPTH`. Negative children are contents and end the walk.
fn check_tree(
    nodes: &[Clipnode],
    hull: usize,
    roots: impl Iterator<Item = i32>,
) -> Result<(), BspError> {
    const NEW: u8 = 0;
    const OPEN: u8 = 1;
    const DONE: u8 = 2;
    let mut state = vec![NEW; nodes.len()];
    // Height of each finished node: 1 + the taller child (leaves count 0).
    let mut height = vec![0usize; nodes.len()];
    for root in roots {
        if root < 0 || state.get(root as usize) == Some(&DONE) {
            continue;
        }
        // Each stack entry is (node, next child to visit).
        let mut stack: Vec<(usize, usize)> = vec![(root as usize, 0)];
        state[root as usize] = OPEN;
        while let Some(&(n, next)) = stack.last() {
            if next < 2 {
                if let Some(top) = stack.last_mut() {
                    top.1 += 1;
                }
                let c = nodes[n].children[next];
                if c < 0 {
                    continue;
                }
                index("clip node child", i64::from(c), nodes.len())?;
                let c = c as usize;
                match state[c] {
                    OPEN => return Err(BspError::TreeCycle { hull }),
                    DONE => {}
                    _ => {
                        state[c] = OPEN;
                        stack.push((c, 0));
                    }
                }
            } else {
                let mut h = 0;
                for c in nodes[n].children {
                    if c >= 0 {
                        h = h.max(height[c as usize]);
                    }
                }
                height[n] = h + 1;
                if height[n] > MAX_TREE_DEPTH {
                    return Err(BspError::TreeDepth {
                        hull,
                        depth: height[n],
                    });
                }
                state[n] = DONE;
                stack.pop();
            }
        }
    }
    Ok(())
}
