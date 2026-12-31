//! `hl.on_class` and `hl.on_player_event`: one event of one class of entity.
//!
//! An event is a name for one or more hooks. A registration is the hook's own handler
//! with a filter on the class of the entity the event happens to, tested before any
//! Lua runs.

use std::ffi::{c_char, CStr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use gs_hooks::surface::EngineApi;
use luajit_sys::*;

use crate::api::{arg_bytes, guarded_raw, handler_ref, loading};
use crate::bind::Binding;
use crate::vm::{HostState, Pending};

/// The most class registrations one script may make.
const LIMIT: usize = 1024;

/// Every event: its name, and the hooks that are that event, each with the argument
/// that names the entity it happens to.
pub(crate) const EVENTS: &[(&str, &[(&str, &str)])] = &[
    ("use", &[("use_entity", "ent")]),
    ("touch", &[("touch", "touched")]),
    ("think", &[("think", "ent")]),
    ("blocked", &[("blocked", "pusher")]),
    ("spawn", &[("spawn", "ent"), ("player_spawn", "player")]),
    ("key_value", &[("key_value", "ent")]),
    ("take_damage", &[("take_damage", "victim")]),
    ("trace_attack", &[("trace_attack", "victim")]),
    ("killed", &[("killed", "victim")]),
    ("take_health", &[("take_health", "player")]),
    ("add_points", &[("add_points", "player")]),
    ("add_points_to_team", &[("add_points_to_team", "player")]),
    (
        "respawn",
        &[("round_respawn", "player"), ("item_respawn", "item")],
    ),
    ("precache", &[("precache", "player")]),
    ("jump", &[("player_jump", "player")]),
    ("duck", &[("player_duck", "player")]),
    ("pre_think", &[("player_pre_think", "ent")]),
    ("post_think", &[("player_post_think", "ent")]),
    ("impulse_commands", &[("impulse_commands", "player")]),
    ("update_client_data", &[("update_client_data", "player")]),
    ("add_player_item", &[("add_player_item", "player")]),
    ("remove_player_item", &[("remove_player_item", "player")]),
    ("give_ammo", &[("give_ammo", "player")]),
    ("reset_max_speed", &[("reset_max_speed", "player")]),
    ("blind", &[("player_blind", "player")]),
    ("can_deploy", &[("can_deploy", "item")]),
    ("post_frame", &[("item_post_frame", "item")]),
    ("send_anim", &[("send_weapon_anim", "item")]),
    ("can_holster", &[("item_can_holster", "item")]),
    ("max_speed", &[("item_max_speed", "item")]),
    ("can_drop", &[("item_can_drop", "item")]),
    ("pre_frame", &[("item_pre_frame", "item")]),
    ("primary_attack", &[("weapon_primary_attack", "item")]),
    ("secondary_attack", &[("weapon_secondary_attack", "item")]),
    ("reload", &[("weapon_reload", "item")]),
    ("idle", &[("weapon_idle", "item")]),
    ("deploy", &[("item_deploy", "item")]),
    ("holster", &[("item_holster", "item")]),
    ("add_to_player", &[("item_add_to_player", "item")]),
    ("add_duplicate", &[("item_add_duplicate", "item")]),
    ("attach_to_player", &[("item_attach_to_player", "item")]),
    ("drop", &[("item_drop", "item")]),
    ("play_empty_sound", &[("weapon_play_empty_sound", "item")]),
    ("reset_empty_sound", &[("weapon_reset_empty_sound", "item")]),
    ("retire", &[("weapon_retire", "item")]),
    ("extract_ammo", &[("weapon_extract_ammo", "item")]),
    ("extract_clip_ammo", &[("weapon_extract_clip_ammo", "item")]),
    ("default_deploy", &[("default_deploy", "item")]),
    ("default_reload", &[("default_reload", "item")]),
    (
        "default_shotgun_reload",
        &[("default_shotgun_reload", "item")],
    ),
    ("kick_back", &[("kick_back", "item")]),
    ("restart", &[("entity_restart", "ent")]),
    ("blood_color", &[("blood_color", "ent")]),
    ("trace_bleed", &[("trace_bleed", "ent")]),
    ("object_caps", &[("object_caps", "ent")]),
    ("get_next_target", &[("next_target", "ent")]),
    ("get_delay", &[("toggle_delay", "ent")]),
    ("on_controls", &[("on_controls", "ent")]),
    ("body_target", &[("body_target", "ent")]),
    (
        "item_update_client_data",
        &[("item_update_client_data", "item")],
    ),
    ("is_in_world", &[("is_in_world", "ent")]),
    ("primary_ammo_index", &[("primary_ammo_index", "item")]),
    ("secondary_ammo_index", &[("secondary_ammo_index", "item")]),
    ("item_slot", &[("item_slot", "item")]),
    ("add_weapon", &[("add_weapon", "item")]),
    ("is_usable", &[("is_useable", "item")]),
    ("should_weapon_idle", &[("should_weapon_idle", "item")]),
    ("on_touching_weapon", &[("on_touching_weapon", "player")]),
    ("is_weapon", &[("is_weapon", "item")]),
    ("activate", &[("activate", "ent")]),
    (
        "set_object_collision_box",
        &[("set_object_collision_box", "ent")],
    ),
    ("is_triggered", &[("is_triggered", "ent")]),
    ("is_moving", &[("is_moving", "ent")]),
    ("is_bsp_model", &[("bsp_model_question", "ent")]),
    ("has_target", &[("has_target", "ent")]),
    ("is_net_client", &[("is_net_client", "ent")]),
    ("team_id", &[("team_id", "ent")]),
    ("ear_position", &[("ear_position", "ent")]),
    ("should_fade_on_death", &[("should_fade_on_death", "ent")]),
    ("fvec_visible", &[("fvec_visible", "ent")]),
    ("classify", &[("classify", "ent")]),
    ("get_gun_position", &[("gun_position", "ent")]),
    ("is_alive", &[("is_alive", "ent")]),
    ("is_player", &[("is_player", "ent")]),
    ("is_bot", &[("is_bot", "ent")]),
    ("center", &[("center", "ent")]),
    ("eye_position", &[("eye_position", "ent")]),
];

/// The test a class registration puts in front of its handler.
pub(crate) struct Filter {
    class: Box<str>,
    /// Which argument of the hook is the entity.
    pub(crate) arg: usize,
    /// The handle's switch: `stop` and `start`.
    on: Arc<AtomicBool>,
}

impl Filter {
    /// Whether the handler runs for the entity `ent`.
    pub(crate) fn passes(&self, eng: &mut dyn EngineApi, ent: Option<u16>) -> bool {
        self.on.load(Ordering::Relaxed)
            && ent
                .and_then(|e| eng.ent(e))
                .is_some_and(|v| v.classname.as_str() == &*self.class)
    }
}

/// What the host functions of a script's class registrations are called in `core`.
pub(crate) const FUNCTIONS: [(&CStr, lua_CFunction); 2] =
    [(c"on_class", on_class), (c"switch", switch)];

/// The bindings an event stands for, with the position of the subject among their
/// arguments.
fn bindings(event: &str, post: bool) -> Option<Vec<(usize, usize)>> {
    let (_, hooks) = EVENTS.iter().find(|(name, _)| *name == event)?;
    Some(
        hooks
            .iter()
            .filter_map(|(hook, subject)| {
                let (index, b) = crate::bind::all()
                    .enumerate()
                    .find(|(_, b)| b.hook == *hook && b.post == post)?;
                Some((index, position(b, subject)?))
            })
            .collect(),
    )
}

fn position(b: &Binding, subject: &str) -> Option<usize> {
    b.args.iter().position(|a| *a == subject)
}

/// `core.on_class(class, event, post, fn)`: the handle's number.
unsafe extern "C-unwind" fn on_class(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host: &mut HostState, l| {
        loading(host, "on_class")?;
        // SAFETY: the arguments stay on the stack while they are read.
        let (class, event) = unsafe {
            let class = gs_proto::text::decode(arg_bytes(l, 1)?).into_owned();
            let event = gs_proto::text::decode(arg_bytes(l, 2)?).into_owned();
            (class, event)
        };
        let post = lua_toboolean(l, 3) != 0;
        let found = bindings(&event, post).ok_or_else(|| {
            let names: Vec<&str> = EVENTS.iter().map(|e| e.0).collect();
            format!(
                "hl.on_class: no event is called {event:?}; the events are {}",
                names.join(", ")
            )
        })?;
        if host.switches.len() >= LIMIT {
            return Err(format!("hl.on_class: at most {LIMIT} registrations"));
        }
        // SAFETY: `l` is the running state.
        let rf = unsafe { handler_ref(l, 4, "on_class")? };
        let on = Arc::new(AtomicBool::new(true));
        for (index, arg) in found {
            let filter = Filter {
                class: class.as_str().into(),
                arg,
                on: Arc::clone(&on),
            };
            host.pending
                .push(Pending::Hook(index, rf, Some(Box::new(filter))));
        }
        host.switches.push(on);
        lua_pushnumber(l, host.switches.len() as f64);
        Ok(1)
    })
}

/// `core.switch(handle, on)`: a handle's `stop` and `start`.
unsafe extern "C-unwind" fn switch(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host: &mut HostState, l| {
        let id = lua_tonumberx(l, 1, std::ptr::null_mut()) as usize;
        if let Some(on) = id.checked_sub(1).and_then(|i| host.switches.get(i)) {
            on.store(lua_toboolean(l, 2) != 0, Ordering::Relaxed);
        }
        Ok(0)
    })
}

/// The registry fields of `core` for these functions.
///
/// SAFETY: `l` is an open state with the `core` table on top; `host` is its state box.
pub(crate) unsafe fn open(l: *mut lua_State, host: *mut HostState) {
    for (name, f) in FUNCTIONS {
        lua_pushlightuserdata(l, host as *mut std::ffi::c_void);
        lua_pushcclosure(l, f, 1);
        lua_setfield(l, -2, name.as_ptr() as *const c_char);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn k1_every_event_names_hooks_that_scripts_can_bind() {
        for (event, hooks) in EVENTS {
            for post in [false, true] {
                let found = bindings(event, post).unwrap_or_default();
                assert_eq!(found.len(), hooks.len(), "{event} post={post}");
            }
        }
    }
}
