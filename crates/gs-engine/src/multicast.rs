//! SV_Multicast and SV_ValidClientMulticast: a multicast that would not fit in a client's buffer is
//! skipped.

use gs_bsp::{point_leafnum, Bsp};

use crate::edict::EdictTable;
use crate::messages::MsgQueues;
use crate::unlag::Slots;

/// Which leaf row decides who hears a multicast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// MSG_PVS: the origin leaf's potentially visible set.
    Pvs,
    /// MSG_PAS: the origin leaf's potentially audible set.
    Pas,
    /// MSG_ALL: every active client, with no leaf test.
    All,
}

/// One multicast, as SV_Multicast is called.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Call {
    /// Edict index of the entity the message is about. `None` for MESSAGE_BEGIN,
    /// which passes NULL. A source gives the group-info filter and, with `one`,
    /// the client it came from.
    pub source: Option<usize>,
    pub origin: [f32; 3],
    pub reach: Reach,
    /// MSG_FL_ONE: the source's own client is not sent it.
    pub one: bool,
    /// Reliable writes go to the netchan, unreliable to the client datagram.
    pub reliable: bool,
}

/// What a multicast can reach: the edicts, the spawned clients, and the map.
pub struct Audience<'a> {
    pub edicts: &'a EdictTable,
    /// `client->active` per player slot. Slot `i` is edict `i + 1`.
    pub active: &'a [bool],
    /// `None` when no map is loaded: the original's `CM_LeafPVS` returns NULL then, and every
    /// active client hears the multicast.
    pub world: Option<&'a Bsp>,
}

impl Audience<'_> {
    /// Whether the server has one slot (`-maxplayers 1`).
    pub fn single_player(&self) -> bool {
        self.active.len() == 1
    }
}

/// Appends `parts`, the message's bytes in order, to each client the
/// call reaches. The bytes a client did not get add to `q.suppressed`.
pub fn multicast(q: &mut MsgQueues, aud: &Audience<'_>, call: Call, parts: &[&[u8]]) {
    let len: u64 = parts.iter().map(|p| p.len() as u64).sum();
    let (groupop, proxies) = (q.groupop, q.proxies);
    visit_reach(aud, aud.active, groupop, proxies, &call, |slot, reached| {
        if reached {
            q.add_multicast(slot, call.reliable, parts);
        } else {
            q.suppressed += len;
        }
    });
}

/// The clients a call reaches, shared by SV_Multicast and EV_Playback. Calls `visit`
/// with each slot in `active` that the source's group filter and the call's `one`
/// exclusion let through, and whether the reach test passed for it. Slot `i` is edict
/// `i + 1`. An HLTV proxy (`proxies`) passes the reach test anywhere, and so does the only
/// player of a server with one slot.
pub fn visit_reach(
    aud: &Audience<'_>,
    active: &[bool],
    groupop: i32,
    proxies: Slots,
    call: &Call,
    mut visit: impl FnMut(usize, bool),
) {
    // The source's group info, if it has an entity.
    let group = call
        .source
        .and_then(|e| aud.edicts.edicts.get(e))
        .map(|e| e.v.groupinfo)
        .filter(|g| *g != 0);

    // The mask row for the origin leaf, or None when there is no map.
    let mask: Option<&[u8]> = match (aud.world, call.reach) {
        (_, Reach::All) | (None, _) => None,
        // CM_LeafPVS: leaf 0 reads its own row of the table, not Mod_LeafPVS's all-visible one.
        (Some(bsp), Reach::Pvs) => bsp.leaf_pvs_row(origin_leaf(bsp, call.origin)).ok(),
        (Some(bsp), Reach::Pas) => bsp.leaf_pas(origin_leaf(bsp, call.origin)).ok(),
    };

    for (slot, &is_active) in active.iter().enumerate() {
        if !is_active {
            continue;
        }
        // The source's own client, when the source is that client's edict.
        if call.one && call.source == Some(slot + 1) {
            continue;
        }
        let client_edict = aud.edicts.edicts.get(slot + 1);
        if let (Some(src), Some(client)) = (group, client_edict) {
            let client_group = client.v.groupinfo;
            if client_group != 0 {
                let overlap = src & client_group != 0;
                let skip = if groupop != 0 {
                    groupop == 1 && overlap
                } else {
                    !overlap
                };
                if skip {
                    continue;
                }
            }
        }

        let valid = aud.single_player()
            || proxies.has(slot)
            || match (mask, aud.world, client_edict) {
                (None, _, _) => true,
                (Some(mask), Some(bsp), Some(client)) => {
                    let leaf = origin_leaf(bsp, client.v.origin);
                    // Leaf 0 has no bit in a row: the client that is in it hears nothing.
                    leaf != 0 && {
                        let bit = leaf - 1;
                        mask[bit >> 3] & (1 << (bit & 7)) != 0
                    }
                }
                _ => false,
            };
        visit(slot, valid);
    }
}

/// `SV_PointLeafnum`. A position the BSP cannot place reads as leaf 0.
fn origin_leaf(bsp: &Bsp, p: [f32; 3]) -> usize {
    point_leafnum(bsp, p).unwrap_or(0)
}
