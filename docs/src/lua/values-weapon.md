<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Values of a weapon

Read with `hl.get(weapon, name)`, write with `hl.set(weapon, name, value)`. The weapon in a player's hands is `hl.get(player, "active_item")`.

A vector is three numbers. An entity is the number of an object, or `nil` for none. Values marked "read only" cannot be written. Guide: [Data by name](../mods/actions.md#data-by-name).

| Name | Type | Meaning |
| --- | --- | --- |
| `weapon_owner` | entity, read only | Entity number of the player who holds the weapon, or none. |
| `next_item` | entity, read only | Next weapon in the same inventory slot, or none. |
| `weapon_id` | integer, read only | Weapon kind number, such as 16 USP, 28 AK-47 or 29 knife. |
| `clip` | integer | Bullets in the clip, -1 for weapons without a clip. |
| `default_ammo` | integer | Ammo that a new copy gives its owner. |
| `primary_ammo_type` | integer, read only | Ammo slot of the main ammo. |
| `secondary_ammo_type` | integer, read only | Ammo slot of the second ammo. |
| `client_clip` | integer, read only | Clip count last sent to the client. |
| `client_weapon_state` | integer, read only | Weapon state bits last sent to the client. |
| `weapon_state` | integer | State bits: 1 USP silenced, 2 glock burst, 4 M4A1 silenced, 8 left elite, 16 famas burst, 32 shield drawn. |
| `item_max_speed` | number, read only | Player speed limit while this weapon is held. |
| `next_primary_attack` | number | Seconds until the primary attack is allowed again. |
| `next_secondary_attack` | number | Seconds until the secondary attack is allowed again. |
| `time_weapon_idle` | number | Seconds until the next idle step. |
| `next_reload` | number | Time of the next reload step. |
| `last_fire` | number | Server time of the last shot, used for spread. |
| `last_fire_time` | number | Server time of the last shot. |
| `decrease_shots_fired` | number | Server time when the shot count starts to fall again. |
| `shots_fired` | integer | Shots in the current burst of fire. |
| `delay_fire` | integer | Whether the next shot must wait for the trigger. |
| `in_reload` | integer | Whether the weapon is reloading. |
| `in_special_reload` | integer | Shell reload step: 0 none, 1 started, 2 loading a shell. |
| `fire_on_empty` | integer | Whether an attack is tried with an empty weapon. |
| `play_empty_sound` | integer | Whether the empty click may play. |
| `accuracy` | number | Current accuracy value of the weapon. |
| `glock18_shoot` | number | Time of the next shot in a glock burst. |
| `glock18_shots_fired` | integer | Shots fired in the glock burst. |
| `famas_shoot` | number | Time of the next shot in a famas burst. |
| `famas_shots_fired` | integer | Shots fired in the famas burst. |
| `burst_spread` | number | Spread used by the famas burst. |
| `swing` | integer | Knife swing counter that picks the animation. |
| `direction` | integer | Side the recoil moves to. True is the positive side. |
| `start_throw` | number | Time when the grenade pin was pulled, 0 for no throw. |
| `release_throw` | number | Throw release time: 0 while attack is held, -1 for none. |
| `started_arming` | integer, read only | Whether bomb planting has started. |
| `armed_time` | number | Server time when the bomb is armed. |
| `bomb_placed_animation` | integer, read only | Whether the planting animation was shown. |
| `item_slot` | integer, read only | Inventory slot of this weapon kind, counted from 0. |
| `item_position` | integer, read only | Position within its slot. |
| `item_flags` | integer, read only | Flag bits of this weapon kind, such as 2 no auto reload and 16 used up. |
| `item_weight` | integer, read only | Weight that ranks weapons for automatic switching. |
| `max_clip` | integer, read only | Size of a full clip, -1 for none. |
| `max_ammo1` | integer, read only | Most reserve ammo of the main kind. |
| `max_ammo2` | integer, read only | Most reserve ammo of the second kind. |
