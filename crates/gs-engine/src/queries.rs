//! Questions about an object that only a script asks: where its bones and attachments are,
//! and which objects its eyes could see.

use gs_bsp::{point_leafnum, Bsp};

use crate::edict::EdictTable;
use crate::signon::in_pset;

/// The world position of bone `bone` of `ent`, posed as a trace poses it.
pub(crate) fn bone_position(table: &EdictTable, ent: u16, bone: usize) -> Option<[f32; 3]> {
    let (bones, _) = crate::studio_trace::bone_matrices(table, usize::from(ent))?;
    bones.get(bone).map(|m| [m[0][3], m[1][3], m[2][3]])
}

/// The world position of attachment `index` of `ent`'s model.
pub(crate) fn attachment(table: &EdictTable, ent: u16, index: usize) -> Option<[f32; 3]> {
    let (bones, model) = crate::studio_trace::bone_matrices(table, usize::from(ent))?;
    let (bone, at) = model.attachment(index)?;
    let m = bones.get(bone)?;
    Some([0, 1, 2].map(|i| m[i][0] * at[0] + m[i][1] * at[1] + m[i][2] * at[2] + m[i][3]))
}

/// The objects in the potentially visible set of `ent`'s eyes, lowest number first.
pub(crate) fn entities_in_pvs(table: &EdictTable, bsp: &Bsp, ent: u16) -> Vec<u16> {
    let Some(v) = table.edicts.get(usize::from(ent)).filter(|e| !e.free) else {
        return Vec::new();
    };
    let eye = [0, 1, 2].map(|i| v.v.origin[i] + v.v.view_ofs[i]);
    let mut set = vec![0; bsp.vis_leaves().div_ceil(8)];
    let Ok(leaf) = point_leafnum(bsp, eye) else {
        return Vec::new();
    };
    if bsp.leaf_pvs_into(leaf, &mut set).is_err() {
        return Vec::new();
    }
    (1..table.num_edicts)
        .filter(|&n| {
            let e = &table.edicts[n];
            !e.free && in_pset(e, Some((bsp, &set)))
        })
        .map(|n| n as u16)
        .collect()
}
