<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Weapon and item events

Picking up, dropping, buying, firing and reloading, and the grenades. How events work: [Events](../mods/events.md).

Each event has a form that runs before the step, `hl.on_NAME`, and one that runs after it, `hl.on_post_NAME`. Before the step you can change an argument with [`hl.set_arg`](events.md#set_arg), or return [`hl.BLOCK`](events.md#block) or [`hl.OVERRIDE`](events.md#override).

| Event | When |
| --- | --- |
| [`add_player_item`](#on_add_player_item) | A weapon is added to a player's inventory. |
| [`remove_player_item`](#on_remove_player_item) | A weapon is removed from a player's inventory. |
| [`drop_player_item`](#on_drop_player_item) | A player drops a weapon. |
| [`remove_all_items`](#on_remove_all_items) | All weapons and items are taken from a player. |
| [`can_have_player_item`](#on_can_have_player_item) | The game asks whether a player may have a weapon. |
| [`has_restrict_item`](#on_has_restrict_item) | The game asks whether an item is restricted. Answering true blocks it. |
| [`player_got_weapon`](#on_player_got_weapon) | A player has received a weapon. The game does nothing more here. |
| [`should_switch_weapon`](#on_should_switch_weapon) | The game asks whether a player switches to a new weapon. |
| [`get_next_best_weapon`](#on_get_next_best_weapon) | The game switches a player away from the current weapon to the next best one. |
| [`dead_player_weapons`](#on_dead_player_weapons) | The game decides which weapons a dead player drops. |
| [`remove_guns`](#on_remove_guns) | The game removes the guns that lie in the world. |
| [`give_named_item`](#on_give_named_item) | A player is given an item by its class name. |
| [`give_ammo`](#on_give_ammo) | A player is given reserve ammo. |
| [`give_shield`](#on_give_shield) | A player is given the tactical shield. |
| [`drop_shield`](#on_drop_shield) | A player drops the tactical shield. |
| [`give_c4`](#on_give_c4) | The game gives the bomb to a Terrorist. |
| [`buy_item`](#on_buy_item) | A player buys from the equipment menu. |
| [`buy_weapon_by_weapon_id`](#on_buy_weapon_by_weapon_id) | A player buys a weapon. |
| [`buy_gun_ammo`](#on_buy_gun_ammo) | A player buys one clip of ammo for a weapon. |
| [`create_weapon_box`](#on_create_weapon_box) | A dropped weapon box is created in the world. |
| [`weaponbox_set_model`](#on_weaponbox_set_model) | A weapon box gets its model. |
| [`can_deploy`](#on_can_deploy) | The game asks whether a weapon can be taken in hand. |
| [`default_deploy`](#on_default_deploy) | A weapon is taken in hand, with its models and animation. |
| [`default_reload`](#on_default_reload) | A weapon that uses a clip starts to reload. |
| [`default_shotgun_reload`](#on_default_shotgun_reload) | A shotgun does the next step of loading shells one at a time. |
| [`item_post_frame`](#on_item_post_frame) | Runs for the weapon in hand, after the player has moved. |
| [`kick_back`](#on_kick_back) | A shot pushes the player's view with recoil. |
| [`send_weapon_anim`](#on_send_weapon_anim) | A weapon animation is sent to the player. |
| [`throw_grenade`](#on_throw_grenade) | A player throws a grenade. |
| [`throw_he_grenade`](#on_throw_he_grenade) | An HE grenade is created and flies. |
| [`throw_flashbang`](#on_throw_flashbang) | A flashbang is created and flies. |
| [`throw_smoke_grenade`](#on_throw_smoke_grenade) | A smoke grenade is created and flies. |
| [`explode_he_grenade`](#on_explode_he_grenade) | An HE grenade explodes. |
| [`explode_flashbang`](#on_explode_flashbang) | A flashbang explodes. |
| [`explode_smoke_grenade`](#on_explode_smoke_grenade) | A smoke grenade starts to smoke. |
| [`use_empty`](#on_use_empty) | A player presses use. |
| [`weapon_primary_attack`](#on_weapon_primary_attack) | A weapon makes its primary attack. |
| [`weapon_secondary_attack`](#on_weapon_secondary_attack) | A weapon makes its secondary attack. |
| [`weapon_reload`](#on_weapon_reload) | A weapon is told to reload, even if nothing can be loaded. |
| [`weapon_idle`](#on_weapon_idle) | Runs each frame for a weapon while no attack button is held. |
| [`item_deploy`](#on_item_deploy) | A weapon is taken in hand. |
| [`item_holster`](#on_item_holster) | A weapon is put away. |
| [`item_add_to_player`](#on_item_add_to_player) | A weapon is added to a player. Answering false refuses it. |
| [`item_add_duplicate`](#on_item_add_duplicate) | A player picks up a weapon of a kind already held. Answering true removes the new copy. |
| [`item_attach_to_player`](#on_item_attach_to_player) | A weapon starts to follow its owner and becomes invisible in the world. |
| [`item_drop`](#on_item_drop) | A weapon is dropped, or removed because it is used up. |
| [`weapon_play_empty_sound`](#on_weapon_play_empty_sound) | A weapon makes the click of an empty gun. |
| [`weapon_reset_empty_sound`](#on_weapon_reset_empty_sound) | A weapon gets ready to play its empty click again. |
| [`weapon_retire`](#on_weapon_retire) | A used up weapon is put away and another one is taken. |
| [`weapon_extract_ammo`](#on_weapon_extract_ammo) | A picked up weapon gives its ammo to the held weapon. |
| [`weapon_extract_clip_ammo`](#on_weapon_extract_clip_ammo) | The ammo in a weapon's clip is moved to the player's reserve. |
| [`item_can_holster`](#on_item_can_holster) | The game asks whether a weapon can be put away. Answering false keeps it in hand. |
| [`item_max_speed`](#on_item_max_speed) | The game asks how fast a player may move with a weapon. |
| [`item_can_drop`](#on_item_can_drop) | The game asks whether the owner may drop a weapon. |
| [`item_pre_frame`](#on_item_pre_frame) | Runs for the weapon in hand, before the player thinks. |
| [`item_respawn`](#on_item_respawn) | A taken item is set to appear again. Blocking it keeps the item gone. |
| [`item_update_client_data`](#on_item_update_client_data) | A player is sent the changes of a weapon's information. |
| [`primary_ammo_index`](#on_primary_ammo_index) | The game asks which ammo slot a weapon uses first. |
| [`secondary_ammo_index`](#on_secondary_ammo_index) | The game asks for the second ammo slot of a weapon. |
| [`item_slot`](#on_item_slot) | The game asks which inventory slot a weapon belongs to. |
| [`add_weapon`](#on_add_weapon) | A player takes a weapon. Answering false means the player does not take it. |
| [`is_useable`](#on_is_useable) | The game asks whether an empty weapon still reloads by itself. |
| [`should_weapon_idle`](#on_should_weapon_idle) | The game asks whether a weapon idles even while a button is held. |
| [`is_weapon`](#on_is_weapon) | The game asks whether an entity is a weapon. |
| [`on_touching_weapon`](#on_on_touching_weapon) | A player touches a weapon box on the ground. |

## on_add_player_item

A weapon is added to a player's inventory.

```lua
hl.on_add_player_item(function(player, item) end)
hl.on_post_add_player_item(function(player, item, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

**Answer** (boolean): Whether the weapon was added.

## on_remove_player_item

A weapon is removed from a player's inventory.

```lua
hl.on_remove_player_item(function(player, item) end)
hl.on_post_remove_player_item(function(player, item, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

**Answer** (boolean): Whether the weapon was removed.

## on_drop_player_item

A player drops a weapon.

```lua
hl.on_drop_player_item(function(player, name) end)
hl.on_post_drop_player_item(function(player, name, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `name` | string | Class name of the weapon, empty for the one in hand. |

**Answer** (integer?): Entity number of the dropped weapon box.

## on_remove_all_items

All weapons and items are taken from a player.

```lua
hl.on_remove_all_items(function(player, remove_suit) end)
hl.on_post_remove_all_items(function(player, remove_suit) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `remove_suit` | boolean | Whether the armor suit is removed too. |

## on_can_have_player_item

The game asks whether a player may have a weapon.

```lua
hl.on_can_have_player_item(function(player, item) end)
hl.on_post_can_have_player_item(function(player, item, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

**Answer** (boolean): Whether the player may have the weapon.

## on_has_restrict_item

The game asks whether an item is restricted. Answering true blocks it.

```lua
hl.on_has_restrict_item(function(player, item, kind) end)
hl.on_post_has_restrict_item(function(player, item, kind, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `item` | integer | Number of the item kind. Cannot be changed. |
| `kind` | integer | How the item is obtained: 0 buying, 1 touching, 2 equipping. Cannot be changed. |

**Answer** (boolean): True if the item is restricted.

## on_player_got_weapon

A player has received a weapon. The game does nothing more here.

```lua
hl.on_player_got_weapon(function(player, item) end)
hl.on_post_player_got_weapon(function(player, item) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

## on_should_switch_weapon

The game asks whether a player switches to a new weapon.

```lua
hl.on_should_switch_weapon(function(player, item) end)
hl.on_post_should_switch_weapon(function(player, item, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

**Answer** (boolean): Whether the player switches to the weapon.

## on_get_next_best_weapon

The game switches a player away from the current weapon to the next best one.

```lua
hl.on_get_next_best_weapon(function(player, current) end)
hl.on_post_get_next_best_weapon(function(player, current, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `current` | integer | Entity number of the weapon to switch away from. Cannot be changed. |

**Answer** (boolean): Whether the player switched.

## on_dead_player_weapons

The game decides which weapons a dead player drops.

```lua
hl.on_dead_player_weapons(function(player) end)
hl.on_post_dead_player_weapons(function(player, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

**Answer** (integer): Drop code: 7 all, 8 the active weapon, 9 none, 13 the best.

## on_remove_guns

The game removes the guns that lie in the world.

```lua
hl.on_remove_guns(function() end)
hl.on_post_remove_guns(function() end)
```

## on_give_named_item

A player is given an item by its class name.

```lua
hl.on_give_named_item(function(player, classname) end)
hl.on_post_give_named_item(function(player, classname, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `classname` | string | Class name of the entity, such as weapon_ak47. |

**Answer** (integer?): Entity number of the given item.

## on_give_ammo

A player is given reserve ammo.

```lua
hl.on_give_ammo(function(player, count, name, max) end)
hl.on_post_give_ammo(function(player, count, name, max, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `count` | integer | Number of bullets to give. |
| `name` | string | Name of the ammo kind, such as 556Nato. |
| `max` | integer | Most bullets the player may carry, or -1 for the normal limit. |

**Answer** (integer): Ammo slot number that got the ammo, -1 for none.

## on_give_shield

A player is given the tactical shield.

```lua
hl.on_give_shield(function(player, deploy) end)
hl.on_post_give_shield(function(player, deploy) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `deploy` | boolean | Whether the shield is also taken in hand. |

## on_drop_shield

A player drops the tactical shield.

```lua
hl.on_drop_shield(function(player, deploy) end)
hl.on_post_drop_shield(function(player, deploy, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `deploy` | boolean | Whether the shield is also taken in hand. |

**Answer** (integer?): Entity number of the dropped shield.

## on_give_c4

The game gives the bomb to a Terrorist.

```lua
hl.on_give_c4(function() end)
hl.on_post_give_c4(function(result) end)
```

**Answer** (integer?): Player who got the bomb.

## on_buy_item

A player buys from the equipment menu.

```lua
hl.on_buy_item(function(player, slot) end)
hl.on_post_buy_item(function(player, slot) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `slot` | integer | Number picked in the menu. |

## on_buy_weapon_by_weapon_id

A player buys a weapon.

```lua
hl.on_buy_weapon_by_weapon_id(function(player, weapon) end)
hl.on_post_buy_weapon_by_weapon_id(function(player, weapon, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `weapon` | integer | Weapon ID number, such as 16 USP or 28 AK-47. |

**Answer** (integer?): Entity number of the bought weapon.

## on_buy_gun_ammo

A player buys one clip of ammo for a weapon.

```lua
hl.on_buy_gun_ammo(function(player, item, blink) end)
hl.on_post_buy_gun_ammo(function(player, item, blink, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `item` | integer | Entity number of the weapon. Cannot be changed. |
| `blink` | boolean | Whether the money display blinks if the player cannot pay. |

**Answer** (boolean): Whether ammo was bought.

## on_create_weapon_box

A dropped weapon box is created in the world.

```lua
hl.on_create_weapon_box(function(item, owner, model, origin_x, origin_y, origin_z, angles_x, angles_y, angles_z, velocity_x, velocity_y, velocity_z, life, pack_ammo) end)
hl.on_post_create_weapon_box(function(item, owner, model, origin_x, origin_y, origin_z, angles_x, angles_y, angles_z, velocity_x, velocity_y, velocity_z, life, pack_ammo, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon to put in the box. Cannot be changed. |
| `owner` | integer? | Entity number of the owner. Cannot be changed. |
| `model` | string | Path or name of the model. |
| `origin_x`, `origin_y`, `origin_z` | number | Position in map units. |
| `angles_x`, `angles_y`, `angles_z` | number | Facing direction as pitch, yaw and roll in degrees. |
| `velocity_x`, `velocity_y`, `velocity_z` | number | Speed and direction in units per second. |
| `life` | number | Seconds before the box disappears. |
| `pack_ammo` | boolean | Whether reserve ammo goes into the box. |

**Answer** (integer?): Entity number of the new box.

## on_weaponbox_set_model

A weapon box gets its model.

```lua
hl.on_weaponbox_set_model(function(weaponbox, model) end)
hl.on_post_weaponbox_set_model(function(weaponbox, model) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `weaponbox` | integer | Entity number of the weapon box. Cannot be changed. |
| `model` | string | Path or name of the model. |

## on_can_deploy

The game asks whether a weapon can be taken in hand.

```lua
hl.on_can_deploy(function(item) end)
hl.on_post_can_deploy(function(item, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

**Answer** (boolean): Whether the weapon can be taken in hand.

## on_default_deploy

A weapon is taken in hand, with its models and animation.

```lua
hl.on_default_deploy(function(item, view_model, weapon_model, anim, anim_ext, skiplocal) end)
hl.on_post_default_deploy(function(item, view_model, weapon_model, anim, anim_ext, skiplocal, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |
| `view_model` | string | Path of the first person model. |
| `weapon_model` | string | Path of the model other players see. |
| `anim` | integer | Number of the animation. |
| `anim_ext` | string | Name that picks the player animations for this weapon. |
| `skiplocal` | boolean | Whether the client that predicts the animation is skipped. |

**Answer** (boolean): Whether the weapon was taken in hand.

## on_default_reload

A weapon that uses a clip starts to reload.

```lua
hl.on_default_reload(function(item, clip_size, anim, delay) end)
hl.on_post_default_reload(function(item, clip_size, anim, delay, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |
| `clip_size` | integer | Number of bullets a full clip holds. |
| `anim` | integer | Number of the animation. |
| `delay` | number | Delay in seconds. |

**Answer** (boolean): Whether the reload started.

## on_default_shotgun_reload

A shotgun does the next step of loading shells one at a time.

```lua
hl.on_default_shotgun_reload(function(item, anim, start_anim, delay, start_delay, sound1, sound2) end)
hl.on_post_default_shotgun_reload(function(item, anim, start_anim, delay, start_delay, sound1, sound2, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |
| `anim` | integer | Number of the animation. |
| `start_anim` | integer | Animation that starts the reload. |
| `delay` | number | Delay in seconds. |
| `start_delay` | number | Seconds the start of the reload takes. |
| `sound1` | string | First reload sound, empty for none. |
| `sound2` | string | Second reload sound, empty for none. |

**Answer** (boolean): Whether the reload step was done.

## on_item_post_frame

Runs for the weapon in hand, after the player has moved.

```lua
hl.on_item_post_frame(function(item) end)
hl.on_post_item_post_frame(function(item) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

## on_kick_back

A shot pushes the player's view with recoil.

```lua
hl.on_kick_back(function(item, up_base, lateral_base, up_modifier, lateral_modifier, up_max, lateral_max, direction_change) end)
hl.on_post_kick_back(function(item, up_base, lateral_base, up_modifier, lateral_modifier, up_max, lateral_max, direction_change) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |
| `up_base` | number | Upward recoil of the first shot. |
| `lateral_base` | number | Sideways recoil of the first shot. |
| `up_modifier` | number | Extra upward recoil for each further shot. |
| `lateral_modifier` | number | Extra sideways recoil for each further shot. |
| `up_max` | number | Largest upward recoil. |
| `lateral_max` | number | Largest sideways recoil. |
| `direction_change` | integer | Chance setting for the sideways recoil to change direction. |

## on_send_weapon_anim

A weapon animation is sent to the player.

```lua
hl.on_send_weapon_anim(function(item, anim, skiplocal) end)
hl.on_post_send_weapon_anim(function(item, anim, skiplocal) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |
| `anim` | integer | Number of the animation. |
| `skiplocal` | boolean | Whether the client that predicts the animation is skipped. |

## on_throw_grenade

A player throws a grenade.

```lua
hl.on_throw_grenade(function(player, item, src_x, src_y, src_z, velocity_x, velocity_y, velocity_z, time, usevent) end)
hl.on_post_throw_grenade(function(player, item, src_x, src_y, src_z, velocity_x, velocity_y, velocity_z, time, usevent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `item` | integer | Entity number of the weapon. Cannot be changed. |
| `src_x`, `src_y`, `src_z` | number | The point where it starts. |
| `velocity_x`, `velocity_y`, `velocity_z` | number | Speed and direction in units per second. |
| `time` | number | Seconds until the grenade explodes. |
| `usevent` | integer | Number of the sound event of the grenade. |

**Answer** (integer?): Entity number of the thrown grenade.

## on_throw_he_grenade

An HE grenade is created and flies.

```lua
hl.on_throw_he_grenade(function(owner, start_x, start_y, start_z, velocity_x, velocity_y, velocity_z, time, team, usevent) end)
hl.on_post_throw_he_grenade(function(owner, start_x, start_y, start_z, velocity_x, velocity_y, velocity_z, time, team, usevent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `owner` | integer | Entity number of the owner. Cannot be changed. |
| `start_x`, `start_y`, `start_z` | number | The start point. |
| `velocity_x`, `velocity_y`, `velocity_z` | number | Speed and direction in units per second. |
| `time` | number | Seconds until the grenade explodes. |
| `team` | integer | Number of the team, 1 Terrorist, 2 CT. |
| `usevent` | integer | Number of the sound event of the grenade. |

**Answer** (integer?): Entity number of the grenade.

## on_throw_flashbang

A flashbang is created and flies.

```lua
hl.on_throw_flashbang(function(owner, start_x, start_y, start_z, velocity_x, velocity_y, velocity_z, time) end)
hl.on_post_throw_flashbang(function(owner, start_x, start_y, start_z, velocity_x, velocity_y, velocity_z, time, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `owner` | integer | Entity number of the owner. Cannot be changed. |
| `start_x`, `start_y`, `start_z` | number | The start point. |
| `velocity_x`, `velocity_y`, `velocity_z` | number | Speed and direction in units per second. |
| `time` | number | Seconds until the grenade explodes. |

**Answer** (integer?): Entity number of the grenade.

## on_throw_smoke_grenade

A smoke grenade is created and flies.

```lua
hl.on_throw_smoke_grenade(function(owner, start_x, start_y, start_z, velocity_x, velocity_y, velocity_z, time, usevent) end)
hl.on_post_throw_smoke_grenade(function(owner, start_x, start_y, start_z, velocity_x, velocity_y, velocity_z, time, usevent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `owner` | integer | Entity number of the owner. Cannot be changed. |
| `start_x`, `start_y`, `start_z` | number | The start point. |
| `velocity_x`, `velocity_y`, `velocity_z` | number | Speed and direction in units per second. |
| `time` | number | Seconds until the grenade explodes. |
| `usevent` | integer | Number of the sound event of the grenade. |

**Answer** (integer?): Entity number of the grenade.

## on_explode_he_grenade

An HE grenade explodes.

```lua
hl.on_explode_he_grenade(function(grenade, fraction, end_pos_x, end_pos_y, end_pos_z, plane_normal_x, plane_normal_y, plane_normal_z, bits) end)
hl.on_post_explode_he_grenade(function(grenade, fraction, end_pos_x, end_pos_y, end_pos_z, plane_normal_x, plane_normal_y, plane_normal_z, bits) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `grenade` | integer | Entity number of the grenade or bomb. Cannot be changed. |
| `fraction` | number | How far along its path the trace got, 0 to 1. |
| `end_pos_x`, `end_pos_y`, `end_pos_z` | number | The end point of the trace at the explosion. |
| `plane_normal_x`, `plane_normal_y`, `plane_normal_z` | number | Direction that the hit surface faces. |
| `bits` | integer | Kind of damage: bits of hl.DMG. |

## on_explode_flashbang

A flashbang explodes.

```lua
hl.on_explode_flashbang(function(grenade, fraction, end_pos_x, end_pos_y, end_pos_z, plane_normal_x, plane_normal_y, plane_normal_z, bits) end)
hl.on_post_explode_flashbang(function(grenade, fraction, end_pos_x, end_pos_y, end_pos_z, plane_normal_x, plane_normal_y, plane_normal_z, bits) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `grenade` | integer | Entity number of the grenade or bomb. Cannot be changed. |
| `fraction` | number | How far along its path the trace got, 0 to 1. |
| `end_pos_x`, `end_pos_y`, `end_pos_z` | number | The end point of the trace at the explosion. |
| `plane_normal_x`, `plane_normal_y`, `plane_normal_z` | number | Direction that the hit surface faces. |
| `bits` | integer | Kind of damage of the explosion: bits of hl.DMG. Cannot be changed. |

## on_explode_smoke_grenade

A smoke grenade starts to smoke.

```lua
hl.on_explode_smoke_grenade(function(grenade) end)
hl.on_post_explode_smoke_grenade(function(grenade) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `grenade` | integer | Entity number of the grenade or bomb. Cannot be changed. |

## on_use_empty

A player presses use.

```lua
hl.on_use_empty(function(player) end)
hl.on_post_use_empty(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_weapon_primary_attack

A weapon makes its primary attack.

```lua
hl.on_weapon_primary_attack(function(item) end)
hl.on_post_weapon_primary_attack(function(item) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

## on_weapon_secondary_attack

A weapon makes its secondary attack.

```lua
hl.on_weapon_secondary_attack(function(item) end)
hl.on_post_weapon_secondary_attack(function(item) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

## on_weapon_reload

A weapon is told to reload, even if nothing can be loaded.

```lua
hl.on_weapon_reload(function(item) end)
hl.on_post_weapon_reload(function(item) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

## on_weapon_idle

Runs each frame for a weapon while no attack button is held.

```lua
hl.on_weapon_idle(function(item) end)
hl.on_post_weapon_idle(function(item) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

## on_item_deploy

A weapon is taken in hand.

```lua
hl.on_item_deploy(function(item) end)
hl.on_post_item_deploy(function(item, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

**Answer** (boolean): Whether the weapon was taken in hand.

## on_item_holster

A weapon is put away.

```lua
hl.on_item_holster(function(item) end)
hl.on_post_item_holster(function(item) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

## on_item_add_to_player

A weapon is added to a player. Answering false refuses it.

```lua
hl.on_item_add_to_player(function(item, player) end)
hl.on_post_item_add_to_player(function(item, player, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

**Answer** (boolean): Whether the player accepts the weapon.

## on_item_add_duplicate

A player picks up a weapon of a kind already held. Answering true removes the new copy.

```lua
hl.on_item_add_duplicate(function(item, copy) end)
hl.on_post_item_add_duplicate(function(item, copy, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |
| `copy` | integer | Entity number of the newly picked up weapon. Cannot be changed. |

**Answer** (boolean): Whether the new copy is removed.

## on_item_attach_to_player

A weapon starts to follow its owner and becomes invisible in the world.

```lua
hl.on_item_attach_to_player(function(item, player) end)
hl.on_post_item_attach_to_player(function(item, player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_item_drop

A weapon is dropped, or removed because it is used up.

```lua
hl.on_item_drop(function(item) end)
hl.on_post_item_drop(function(item) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

## on_weapon_play_empty_sound

A weapon makes the click of an empty gun.

```lua
hl.on_weapon_play_empty_sound(function(item) end)
hl.on_post_weapon_play_empty_sound(function(item) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

## on_weapon_reset_empty_sound

A weapon gets ready to play its empty click again.

```lua
hl.on_weapon_reset_empty_sound(function(item) end)
hl.on_post_weapon_reset_empty_sound(function(item) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

## on_weapon_retire

A used up weapon is put away and another one is taken.

```lua
hl.on_weapon_retire(function(item) end)
hl.on_post_weapon_retire(function(item) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

## on_weapon_extract_ammo

A picked up weapon gives its ammo to the held weapon.

```lua
hl.on_weapon_extract_ammo(function(item, original) end)
hl.on_post_weapon_extract_ammo(function(item, original, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |
| `original` | integer | Entity number of the held weapon that gets the ammo. Cannot be changed. |

**Answer** (boolean): Whether ammo was taken.

## on_weapon_extract_clip_ammo

The ammo in a weapon's clip is moved to the player's reserve.

```lua
hl.on_weapon_extract_clip_ammo(function(item) end)
hl.on_post_weapon_extract_clip_ammo(function(item, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

**Answer** (integer): Amount of ammo given, -1 for nothing.

## on_item_can_holster

The game asks whether a weapon can be put away. Answering false keeps it in hand.

```lua
hl.on_item_can_holster(function(item) end)
hl.on_post_item_can_holster(function(item, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

**Answer** (boolean): Whether the weapon can be put away.

## on_item_max_speed

The game asks how fast a player may move with a weapon.

```lua
hl.on_item_max_speed(function(item) end)
hl.on_post_item_max_speed(function(item, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

**Answer** (number): Maximum player speed with the weapon.

## on_item_can_drop

The game asks whether the owner may drop a weapon.

```lua
hl.on_item_can_drop(function(item) end)
hl.on_post_item_can_drop(function(item, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

**Answer** (boolean): Whether the weapon can be dropped.

## on_item_pre_frame

Runs for the weapon in hand, before the player thinks.

```lua
hl.on_item_pre_frame(function(item) end)
hl.on_post_item_pre_frame(function(item) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

## on_item_respawn

A taken item is set to appear again. Blocking it keeps the item gone.

```lua
hl.on_item_respawn(function(item) end)
hl.on_post_item_respawn(function(item) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

## on_item_update_client_data

A player is sent the changes of a weapon's information.

```lua
hl.on_item_update_client_data(function(item, player) end)
hl.on_post_item_update_client_data(function(item, player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_primary_ammo_index

The game asks which ammo slot a weapon uses first.

```lua
hl.on_primary_ammo_index(function(item) end)
hl.on_post_primary_ammo_index(function(item, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

**Answer** (integer): Ammo slot number, -1 for none.

## on_secondary_ammo_index

The game asks for the second ammo slot of a weapon.

```lua
hl.on_secondary_ammo_index(function(item) end)
hl.on_post_secondary_ammo_index(function(item, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

**Answer** (integer): Ammo slot number, -1 for none.

## on_item_slot

The game asks which inventory slot a weapon belongs to.

```lua
hl.on_item_slot(function(item) end)
hl.on_post_item_slot(function(item, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

**Answer** (integer): Inventory slot, counted from 1.

## on_add_weapon

A player takes a weapon. Answering false means the player does not take it.

```lua
hl.on_add_weapon(function(item, player) end)
hl.on_post_add_weapon(function(item, player, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

**Answer** (boolean): Whether the player takes the weapon.

## on_is_useable

The game asks whether an empty weapon still reloads by itself.

```lua
hl.on_is_useable(function(item) end)
hl.on_post_is_useable(function(item, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

**Answer** (boolean): Whether the empty weapon can still be used.

## on_should_weapon_idle

The game asks whether a weapon idles even while a button is held.

```lua
hl.on_should_weapon_idle(function(item) end)
hl.on_post_should_weapon_idle(function(item, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

**Answer** (boolean): Whether the weapon idles while a button is held.

## on_is_weapon

The game asks whether an entity is a weapon.

```lua
hl.on_is_weapon(function(item) end)
hl.on_post_is_weapon(function(item, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `item` | integer | Entity number of the weapon. Cannot be changed. |

**Answer** (boolean): Whether it is a weapon.

## on_on_touching_weapon

A player touches a weapon box on the ground.

```lua
hl.on_on_touching_weapon(function(player, weaponbox) end)
hl.on_post_on_touching_weapon(function(player, weaponbox) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `weaponbox` | integer | Entity number of the weapon box. Cannot be changed. |
