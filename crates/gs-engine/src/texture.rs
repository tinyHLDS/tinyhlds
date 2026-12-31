//! The texture a segment hits on a brush surface: TraceTexture and the BSP walk it runs,
//! SurfaceAtPoint.

use std::sync::{Arc, LazyLock};

use gs_bsp::{Bsp, MipTex};
use gs_proto::text::Text as _;

use crate::edict::EdictTable;
use crate::world::{ModelRef, TraceVars, World};
use gs_bsp::mathlib::{angle_vectors, dot};

/// TEX_SPECIAL: a sky or slime texinfo.
const TEX_SPECIAL: i32 = 1;

/// The texture name of the surface the segment `v1`..`v2` hits, in the world (`ent`
/// 0 or a slot past the table) or in brush entity `ent`. None for a studio or
/// non-brush model, a free slot, or a segment that hits no surface.
pub fn trace_texture<'a>(
    bsp: Option<&'a Bsp>,
    models: &'a [ModelRef],
    edicts: &EdictTable,
    ent: u16,
    v1: [f32; 3],
    v2: [f32; 3],
) -> Option<&'a Arc<str>> {
    let bsp = bsp?;
    let (bsp, face) = trace_face(bsp, models, edicts, ent, v1, v2)?;
    let miptex = bsp.texinfo[usize::from(bsp.faces[face].texinfo)].miptex;
    Some(texture_name(bsp, miptex))
}

/// The BSP and face index `trace_texture` names: the surface SurfaceAtPoint returns from the
/// entity's model for the segment in that model's space (TraceTexture).
fn trace_face<'a>(
    bsp: &'a Bsp,
    models: &'a [ModelRef],
    edicts: &EdictTable,
    ent: u16,
    v1: [f32; 3],
    v2: [f32; 3],
) -> Option<(&'a Bsp, usize)> {
    let entity = match usize::from(ent) {
        0 => None,
        n => edicts.edicts.get(n),
    };
    let (start, end, root) = match entity {
        None => (v1, v2, 0),
        Some(ed) => {
            let modelindex = usize::from(ed.v.modelindex);
            let model = models.get(modelindex)?;
            let (model_bsp, submodel) = match model {
                ModelRef::Brush(submodel) => (bsp, *submodel),
                ModelRef::ExternalBrush(model_bsp) => (model_bsp.as_ref(), 0),
                ModelRef::Studio | ModelRef::Other => return None,
            };
            if submodel >= model_bsp.models.len() {
                return None;
            }
            // SV_HullForBsp with a zero box: hull 0, offset by the origin.
            let world = World {
                bsp,
                models,
                edicts,
                vars: TraceVars::default(),
            };
            let (hull, offset) = world.hull_for_bsp(ed, [0.0; 3], [0.0; 3])?;
            let mut start = sub(v1, offset);
            let mut end = sub(v2, offset);
            let a = ed.v.angles;
            if a[0] != 0.0 || a[1] != 0.0 || a[2] != 0.0 {
                let [forward, right, up] = angle_vectors(a);
                let rot = |t: [f32; 3]| [dot(forward, t), -dot(right, t), dot(up, t)];
                start = rot(start);
                end = rot(end);
            }
            // The walk starts at the hull's first clip node, which is headnode[0].
            return surface_at_point(model_bsp, hull.root(), start, end)
                .map(|face| (model_bsp, face));
        }
    };
    surface_at_point(bsp, root, start, end).map(|face| (bsp, face))
}

/// `node` is a child of the render tree: a node index, or a negative leaf, which
/// holds no surface. Returns the face index of the surface the segment crosses.
fn surface_at_point(bsp: &Bsp, node: i32, start: [f32; 3], end: [f32; 3]) -> Option<usize> {
    let n = bsp.nodes.get(usize::try_from(node).ok()?)?;
    let plane = &bsp.planes[n.plane as usize];
    // Only `front` is stored in a float; the rest stays on the x87 stack up to `mid`.
    let front = dot(start, plane.normal) - plane.dist;
    let back = f64::from(dot(end, plane.normal)) - f64::from(plane.dist);
    let s = usize::from(front < 0.0);
    let t = usize::from(back < 0.0);
    if t == s {
        return surface_at_point(bsp, n.children[s], start, end);
    }
    let frac = f64::from(front) / (f64::from(front) - back);
    let mid = std::array::from_fn(|i| {
        let (s, e) = (f64::from(start[i]), f64::from(end[i]));
        ((e - s) * frac + s) as f32
    });
    if let Some(face) = surface_at_point(bsp, n.children[s], start, mid) {
        return Some(face);
    }
    let first = usize::from(n.first_face);
    for face in first..first + usize::from(n.num_faces) {
        if face_holds(bsp, face, mid) {
            return Some(face);
        }
    }
    surface_at_point(bsp, n.children[s ^ 1], mid, end)
}

/// Whether the point `mid` lies in the texture-space box of face `face`: the int texture
/// coordinates against texturemins and extents.
fn face_holds(bsp: &Bsp, face: usize, mid: [f32; 3]) -> bool {
    let texinfo = &bsp.texinfo[usize::from(bsp.faces[face].texinfo)];
    let (tmins, extents) = surface_extents(bsp, face);
    let [s0, s1, s2, s3] = texinfo.s_vecs;
    let [t0, t1, t2, t3] = texinfo.t_vecs;
    let ds = (f64::from(dot(mid, [s0, s1, s2])) + f64::from(s3)) as i32;
    let dt = (f64::from(dot(mid, [t0, t1, t2])) + f64::from(t3)) as i32;
    ds >= tmins[0] && dt >= tmins[1] && ds - tmins[0] <= extents[0] && dt - tmins[1] <= extents[1]
}

/// The texturemins and extents of face `face`, as the loader sets them: the CalcSurfaceExtents box,
/// then the branches of the face loader that replace it for sky, scroll, turbulent and TEX_SPECIAL
/// texinfos.
fn surface_extents(bsp: &Bsp, face: usize) -> ([i32; 2], [i32; 2]) {
    let f = &bsp.faces[face];
    let texinfo = &bsp.texinfo[usize::from(f.texinfo)];
    let vecs = [texinfo.s_vecs, texinfo.t_vecs];
    let mut mins = [999_999.0f32; 2];
    let mut maxs = [-99_999.0f32; 2];
    for i in 0..usize::from(f.num_edges) {
        let se = bsp.surfedges[f.first_edge as usize + i];
        let v = if se >= 0 {
            bsp.edges[se as usize][0]
        } else {
            bsp.edges[(-se) as usize][1]
        };
        let p = bsp.vertices[usize::from(v)];
        for j in 0..2 {
            // The C sums in double and stores the sum in a float `val`.
            let val = (f64::from(p[0]) * f64::from(vecs[j][0])
                + f64::from(p[1]) * f64::from(vecs[j][1])
                + f64::from(p[2]) * f64::from(vecs[j][2])
                + f64::from(vecs[j][3])) as f32;
            if val < mins[j] {
                mins[j] = val;
            }
            if val > maxs[j] {
                maxs[j] = val;
            }
        }
    }
    let mut tmins = [0i32; 2];
    let mut extents = [0i32; 2];
    for j in 0..2 {
        let bmin = (mins[j] / 16.0).floor() as i32;
        let bmax = (maxs[j] / 16.0).ceil() as i32;
        tmins[j] = bmin * 16;
        extents[j] = (bmax - bmin) * 16;
    }

    let name = texture_name(bsp, texinfo.miptex).raw();
    if name.starts_with(b"sky") {
        return (tmins, extents);
    }
    if name.starts_with(b"scroll") {
        return (tmins, texture_size(bsp, texinfo.miptex));
    }
    let turbulent = name.first() == Some(&b'!')
        || starts_with_nocase(&name, b"laser")
        || starts_with_nocase(&name, b"water");
    if turbulent {
        return ([-8192; 2], [16384; 2]);
    }
    if texinfo.flags & TEX_SPECIAL != 0 {
        return (tmins, texture_size(bsp, texinfo.miptex));
    }
    (tmins, extents)
}

/// The miptex `miptex` of the BSP, or None for a missing one (a -1 index).
fn miptex_of(bsp: &Bsp, miptex: i32) -> Option<&MipTex> {
    let index = usize::try_from(miptex).ok()?;
    bsp.textures.get(index)?.as_ref()
}

/// The name of miptex `miptex`. A missing texture is the engine's placeholder, whose name is not
/// set, so it is empty.
fn texture_name(bsp: &Bsp, miptex: i32) -> &Arc<str> {
    static UNSET: LazyLock<Arc<str>> = LazyLock::new(Arc::default);
    miptex_of(bsp, miptex).map_or(&UNSET, |t| &t.name)
}

/// The width and height of a miptex, the placeholder's 16 by 16 when it is missing. Its pixels are
/// for a renderer.
fn texture_size(bsp: &Bsp, miptex: i32) -> [i32; 2] {
    miptex_of(bsp, miptex).map_or([16, 16], |t| [t.width as i32, t.height as i32])
}

fn starts_with_nocase(name: &[u8], prefix: &[u8]) -> bool {
    name.len() >= prefix.len() && name[..prefix.len()].eq_ignore_ascii_case(prefix)
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edict::{EdictTable, MOVETYPE_PUSH, SOLID_BSP};
    use gs_hooks::surface::EntVars;

    /// The map the world tests use. Its faces, from testdata/maps/testroom.map:
    /// brush 1 floor, a top at z=0 (TESTBLU), brush 3 wall_w, whose inner face is
    /// the plane x=-256 (TESTRED), brush 5 wall_s, whose inner face is y=-256 (TESTRED).
    fn testroom() -> Bsp {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/maps/testroom.bsp"
        );
        Bsp::parse(&std::fs::read(path).expect("testroom.bsp")).expect("testroom parses")
    }

    /// Slot 0 is `Other`, slot 1 the world (brush 0, the map has no submodels),
    /// slot 2 a studio model.
    const MODELS: [ModelRef; 3] = [ModelRef::Other, ModelRef::Brush(0), ModelRef::Studio];

    /// An edict table with a brush entity in slot 1 at `origin` and `angles`.
    fn brush_entity(origin: [f32; 3], angles: [f32; 3]) -> EdictTable {
        let mut t = EdictTable::new(0, 8);
        t.edicts[1].v = EntVars {
            solid: SOLID_BSP,
            movetype: MOVETYPE_PUSH,
            modelindex: 1,
            origin,
            angles,
            ..EntVars::default()
        };
        t
    }

    /// The original: the segment from (-100,0,128) to (-300,0,128) in the world. It crosses the
    /// inner face of wall_w at x=-256, a TESTRED face.
    const WALL_W_START: [f32; 3] = [-100.0, 0.0, 128.0];
    const WALL_W_END: [f32; 3] = [-300.0, 0.0, 128.0];

    /// The original (TraceTexture) on the world, with the BSP walk. A segment straight down onto
    /// the floor top (z=0, TESTBLU, the x and y are clear of centre_box at +-32) returns that
    /// face's texture.
    #[test]
    fn floor_hit_returns_the_floor_texture() {
        let bsp = testroom();
        let edicts = EdictTable::new(0, 8);
        let name = trace_texture(
            Some(&bsp),
            &MODELS,
            &edicts,
            0,
            [100.0, 100.0, 100.0],
            [100.0, 100.0, -100.0],
        );
        assert_eq!(name.map(|n| &**n), Some("TESTBLU"));
        // A slot past the table is the world too.
        let past = trace_texture(
            Some(&bsp),
            &MODELS,
            &edicts,
            99,
            [100.0, 100.0, 100.0],
            [100.0, 100.0, -100.0],
        );
        assert_eq!(past.map(|n| &**n), Some("TESTBLU"));
    }

    /// The original (TraceTexture) returns NULL when the segment passes no surface. (100,100,100)
    /// to (100,100,80) stays between z=80 and z=100. No face plane (z=0, z=64, z=256) is crossed,
    /// so the BSP walk never splits and returns none.
    #[test]
    fn segment_hitting_nothing_returns_none() {
        let bsp = testroom();
        let edicts = EdictTable::new(0, 8);
        let name = trace_texture(
            Some(&bsp),
            &MODELS,
            &edicts,
            0,
            [100.0, 100.0, 100.0],
            [100.0, 100.0, 80.0],
        );
        assert_eq!(name, None);
    }

    /// SV_HullForBsp for an origin offset. Entity 1 sits at (1000,0,0), angles 0. The model-space
    /// segment is the world's WALL_W segment: (900,0,128) - (1000,0,0) = (-100,0,128), and
    /// (700,0,128) - (1000,0,0) = (-300,0,128). It must hit the same face as the world, a TESTRED
    /// face.
    #[test]
    fn origin_offset_brush_entity_returns_its_face() {
        let bsp = testroom();
        let world = EdictTable::new(0, 8);
        let want = trace_face(&bsp, &MODELS, &world, 0, WALL_W_START, WALL_W_END)
            .expect("the reference segment hits wall_w")
            .1;
        let t = brush_entity([1000.0, 0.0, 0.0], [0.0; 3]);
        let got = trace_face(
            &bsp,
            &MODELS,
            &t,
            1,
            [900.0, 0.0, 128.0],
            [700.0, 0.0, 128.0],
        );
        assert_eq!(got.map(|(_, face)| face), Some(want));
        let name = trace_texture(
            Some(&bsp),
            &MODELS,
            &t,
            1,
            [900.0, 0.0, 128.0],
            [700.0, 0.0, 128.0],
        );
        assert_eq!(name.map(|n| &**n), Some("TESTRED"));
    }

    /// The AngleVectors rotation (the block after SV_HullForBsp). Entity 1 at the origin with yaw
    /// 90: forward (0,1,0), right (1,0,0), up (0,0,1). The rotation maps a world point t to
    /// (dot(forward,t), -dot(right,t), dot(up,t)) = (t.y, -t.x, t.z). So the world segment
    /// (0,-100,128) to (0,-300,128) becomes (-100,0,128) to (-300,0,128), the reference segment,
    /// and it hits the same wall_w face. Without the rotation the same segment crosses y=-256 at
    /// wall_s instead, a different face.
    #[test]
    fn rotated_brush_entity_returns_the_face_of_the_rotated_segment() {
        let bsp = testroom();
        let world = EdictTable::new(0, 8);
        let want = trace_face(&bsp, &MODELS, &world, 0, WALL_W_START, WALL_W_END)
            .expect("the reference segment hits wall_w")
            .1;
        let unrotated = trace_face(
            &bsp,
            &MODELS,
            &world,
            0,
            [0.0, -100.0, 128.0],
            [0.0, -300.0, 128.0],
        )
        .expect("the unrotated segment hits wall_s")
        .1;
        assert_ne!(unrotated, want, "rotation changes the face");

        let t = brush_entity([0.0; 3], [0.0, 90.0, 0.0]);
        let got = trace_face(
            &bsp,
            &MODELS,
            &t,
            1,
            [0.0, -100.0, 128.0],
            [0.0, -300.0, 128.0],
        );
        assert_eq!(got.map(|(_, face)| face), Some(want));
    }

    /// `TraceTexture` reads the returned surface from the entity's model, not from the world model.
    /// `watertest` has a different face table and texture table from `testroom`, so reading that
    /// face through the world either gives a wrong name or indexes past its faces.
    #[test]
    fn an_external_bsp_trace_texture_reads_its_own_surface() {
        let world = testroom();
        let external = std::sync::Arc::new(
            Bsp::parse(
                &std::fs::read(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../testdata/maps/watertest.bsp"
                ))
                .expect("watertest.bsp"),
            )
            .expect("watertest parses"),
        );
        let models = [
            ModelRef::Other,
            ModelRef::Brush(0),
            ModelRef::ExternalBrush(std::sync::Arc::clone(&external)),
        ];
        let mut edicts = brush_entity([0.0; 3], [0.0; 3]);
        edicts.edicts[1].v.modelindex = 2;
        let name = trace_texture(
            Some(&world),
            &models,
            &edicts,
            1,
            [-120.0, -120.0, 200.0],
            [-117.0, -120.0, -200.0],
        );
        assert_eq!(name.map(|n| &**n), Some("!TESTWATER"));
    }

    /// The original: a studio model (`pmodel->type` is not mod_brush) returns NULL before any walk.
    /// Slot 2 is a studio entity.
    #[test]
    fn studio_model_entity_returns_none() {
        let bsp = testroom();
        let mut t = EdictTable::new(0, 8);
        t.edicts[2].v = EntVars {
            solid: SOLID_BSP,
            movetype: MOVETYPE_PUSH,
            modelindex: 2,
            ..EntVars::default()
        };
        let name = trace_texture(Some(&bsp), &MODELS, &t, 2, WALL_W_START, WALL_W_END);
        assert_eq!(name, None);
    }

    /// The free edict: a freed slot has modelindex 0, and g_psv.models[0] is NULL, so TraceTexture
    /// returns NULL. Slot 3 is free.
    #[test]
    fn free_edict_returns_none() {
        let bsp = testroom();
        let t = EdictTable::new(0, 8);
        let name = trace_texture(Some(&bsp), &MODELS, &t, 3, WALL_W_START, WALL_W_END);
        assert_eq!(name, None);
    }
}
