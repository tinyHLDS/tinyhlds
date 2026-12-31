<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Damage and death events

Shots, hits, wounds, deaths and what is left of the dead. How events work: [Events](../mods/events.md).

Each event has a form that runs before the step, `hl.on_NAME`, and one that runs after it, `hl.on_post_NAME`. Before the step you can change an argument with [`hl.set_arg`](events.md#set_arg), or return [`hl.BLOCK`](events.md#block) or [`hl.OVERRIDE`](events.md#override).

| Event | When |
| --- | --- |
| [`trace_attack`](#on_trace_attack) | A bullet or beam hits something. Changes to damage, hit group and hit point count. |
| [`take_damage`](#on_take_damage) | A player or another entity takes damage. The answer says whether damage was taken. |
| [`take_damage_impulse`](#on_take_damage_impulse) | A hit slows down a player and can push the player back. |
| [`check_time_based_damage`](#on_check_time_based_damage) | The game applies damage over time, such as poison, and drowning recovery. |
| [`fplayer_can_take_damage`](#on_fplayer_can_take_damage) | The game asks whether an attacker may hurt a player. |
| [`fplayer_fall_damage`](#on_fplayer_fall_damage) | The game works out how much damage a fall does to a player. |
| [`killed`](#on_killed) | A player or another entity is killed. |
| [`player_killed`](#on_player_killed) | The game rules handle a player's death, including score and money. |
| [`death_notice`](#on_death_notice) | The game prepares the kill message for a death. |
| [`send_death_message`](#on_send_death_message) | The kill message is sent to the clients. |
| [`pain`](#on_pain) | A player makes a pain sound after a hit. |
| [`death_sound`](#on_death_sound) | A dying player makes the death sound. |
| [`blind`](#on_blind) | A player's screen is blinded by a flash. |
| [`player_blind`](#on_player_blind) | A flashbang blinds a player. |
| [`fire_bullets`](#on_fire_bullets) | Bullets are fired from an entity. |
| [`fire_buckshots`](#on_fire_buckshots) | A shotgun blast of pellets is fired. |
| [`fire_bullets3`](#on_fire_bullets3) | A player's gun fires a bullet that can go through things. |
| [`is_penetrable_entity`](#on_is_penetrable_entity) | The game asks whether a bullet can go on through what it hit. Answering false stops it. |
| [`clear_multi_damage`](#on_clear_multi_damage) | The stored hits of an attack are thrown away before new ones are collected. |
| [`add_multi_damage`](#on_add_multi_damage) | One hit is added to the damage that is collected for an entity. |
| [`apply_multi_damage`](#on_apply_multi_damage) | The collected damage is applied to the entity that was hit. |
| [`blood_color`](#on_blood_color) | The game asks what color an entity bleeds. |
| [`trace_bleed`](#on_trace_bleed) | Blood marks are made behind an entity that was hit. |
| [`spawn_head_gib`](#on_spawn_head_gib) | A head is thrown off a killed player or entity. |
| [`spawn_random_gibs`](#on_spawn_random_gibs) | Body pieces are thrown off a killed player or entity. |
| [`gib_spawn`](#on_gib_spawn) | A new body piece gets its model. |
| [`gib_bounce_touch`](#on_gib_bounce_touch) | A flying body piece bounces off something. |
| [`gib_wait_till_land`](#on_gib_wait_till_land) | A body piece checks whether it has landed. |

## on_trace_attack

A bullet or beam hits something. Changes to damage, hit group and hit point count.

```lua
hl.on_trace_attack(function(victim, attacker, damage, dir_x, dir_y, dir_z, hitgroup, bits, end_pos_x, end_pos_y, end_pos_z) end)
hl.on_post_trace_attack(function(victim, attacker, damage, dir_x, dir_y, dir_z, hitgroup, bits, end_pos_x, end_pos_y, end_pos_z) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `victim` | integer | Entity number of the one who is hit or killed. |
| `attacker` | integer | Entity number of the attacker who gets the credit. |
| `damage` | number | Amount of damage in health points. |
| `dir_x`, `dir_y`, `dir_z` | number | Direction of the shot or attack. |
| `hitgroup` | integer | Body part hit: 1 head, 2 chest, 3 stomach, 4 and 5 arms, 6 and 7 legs. |
| `bits` | integer | Damage type as bit flags, such as 2 for bullet and 32 for fall. |
| `end_pos_x`, `end_pos_y`, `end_pos_z` | number | The point where the hit happens. |

## on_take_damage

A player or another entity takes damage. The answer says whether damage was taken.

```lua
hl.on_take_damage(function(victim, inflictor, attacker, damage, bits) end)
hl.on_post_take_damage(function(victim, inflictor, attacker, damage, bits, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `victim` | integer | Entity number of the one who is hit or killed. |
| `inflictor` | integer | Entity number of the thing that did the damage, such as a grenade or weapon. |
| `attacker` | integer | Entity number of the attacker who gets the credit. |
| `damage` | number | Amount of damage in health points. |
| `bits` | integer | Damage type as bit flags, such as 2 for bullet and 32 for fall. |

**Answer** (boolean): Whether the damage was taken.

## on_take_damage_impulse

A hit slows down a player and can push the player back.

```lua
hl.on_take_damage_impulse(function(player, attacker, knockback, velocity_modifier) end)
hl.on_post_take_damage_impulse(function(player, attacker, knockback, velocity_modifier) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `attacker` | integer | Entity number of the attacker who gets the credit. |
| `knockback` | number | Strength of the push backward. |
| `velocity_modifier` | number | Speed factor after the hit, 1 is normal. |

## on_check_time_based_damage

The game applies damage over time, such as poison, and drowning recovery.

```lua
hl.on_check_time_based_damage(function(player) end)
hl.on_post_check_time_based_damage(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_fplayer_can_take_damage

The game asks whether an attacker may hurt a player.

```lua
hl.on_fplayer_can_take_damage(function(player, attacker) end)
hl.on_post_fplayer_can_take_damage(function(player, attacker, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `attacker` | integer | Entity number of the attacker who gets the credit. |

**Answer** (boolean): Whether the attacker may hurt the player.

## on_fplayer_fall_damage

The game works out how much damage a fall does to a player.

```lua
hl.on_fplayer_fall_damage(function(player) end)
hl.on_post_fplayer_fall_damage(function(player, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

**Answer** (number): Damage of the fall.

## on_killed

A player or another entity is killed.

```lua
hl.on_killed(function(victim, inflictor, attacker, gib) end)
hl.on_post_killed(function(victim, inflictor, attacker, gib) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `victim` | integer | Entity number of the one who is hit or killed. |
| `inflictor` | integer? | Entity number of the thing that did the damage, such as a grenade or weapon. |
| `attacker` | integer | Entity number of the attacker who gets the credit. |
| `gib` | integer | How the body breaks apart: 0 normal, 1 never, 2 always. |

## on_player_killed

The game rules handle a player's death, including score and money.

```lua
hl.on_player_killed(function(victim, killer, inflictor) end)
hl.on_post_player_killed(function(victim, killer, inflictor) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `victim` | integer | Entity number of the one who is hit or killed. Cannot be changed. |
| `killer` | integer | Entity number of the killer. |
| `inflictor` | integer? | Entity number of the thing that did the damage, such as a grenade or weapon. |

## on_death_notice

The game prepares the kill message for a death.

```lua
hl.on_death_notice(function(victim, killer, inflictor) end)
hl.on_post_death_notice(function(victim, killer, inflictor) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `victim` | integer | Entity number of the one who is hit or killed. Cannot be changed. |
| `killer` | integer | Entity number of the killer. |
| `inflictor` | integer? | Entity number of the thing that did the damage, such as a grenade or weapon. |

## on_send_death_message

The kill message is sent to the clients.

```lua
hl.on_send_death_message(function(killer, victim, assister, inflictor, weapon, flags, rarity) end)
hl.on_post_send_death_message(function(killer, victim, assister, inflictor, weapon, flags, rarity) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `killer` | integer? | Entity number of the killer. |
| `victim` | integer | Entity number of the one who is hit or killed. Cannot be changed. |
| `assister` | integer? | Player number of the helper in the kill, if any. |
| `inflictor` | integer? | Entity number of the thing that did the damage, such as a grenade or weapon. Cannot be changed. |
| `weapon` | string | Name of the weapon shown in the kill message. |
| `flags` | integer | Bit flags of details shown in the kill message. |
| `rarity` | integer | Bit flags of special kill kinds shown in the kill message. |

## on_pain

A player makes a pain sound after a hit.

```lua
hl.on_pain(function(player, hitgroup, has_armor) end)
hl.on_post_pain(function(player, hitgroup, has_armor) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `hitgroup` | integer | Body part hit: 1 head, 2 chest, 3 stomach, 4 and 5 arms, 6 and 7 legs. |
| `has_armor` | boolean | Whether the hit place has armor. |

## on_death_sound

A dying player makes the death sound.

```lua
hl.on_death_sound(function(player) end)
hl.on_post_death_sound(function(player) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |

## on_blind

A player's screen is blinded by a flash.

```lua
hl.on_blind(function(player, duration, hold, fade, alpha) end)
hl.on_post_blind(function(player, duration, hold, fade, alpha) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `duration` | number | Seconds the screen takes to fade. |
| `hold` | number | Time in seconds it stays fully shown. |
| `fade` | number | Seconds the blindness takes to fade out. |
| `alpha` | integer | How strong the white screen is, 0 to 255. |

## on_player_blind

A flashbang blinds a player.

```lua
hl.on_player_blind(function(player, attacker, fade_time, fade_hold, alpha) end)
hl.on_post_player_blind(function(player, attacker, fade_time, fade_hold, alpha) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. Cannot be changed. |
| `attacker` | integer? | Entity number of the attacker who gets the credit. |
| `fade_time` | number | Seconds the blindness takes to fade out. |
| `fade_hold` | number | Seconds the screen stays fully blinded. |
| `alpha` | integer | How strong the white screen is, 0 to 255. |

## on_fire_bullets

Bullets are fired from an entity.

```lua
hl.on_fire_bullets(function(entity, shots, src_x, src_y, src_z, dir_x, dir_y, dir_z, spread_x, spread_y, spread_z, distance, bullet_type, tracer_freq, damage, attacker) end)
hl.on_post_fire_bullets(function(entity, shots, src_x, src_y, src_z, dir_x, dir_y, dir_z, spread_x, spread_y, spread_z, distance, bullet_type, tracer_freq, damage, attacker) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `entity` | integer | Entity number of the shooter. Cannot be changed. |
| `shots` | integer | Number of bullets or pellets. |
| `src_x`, `src_y`, `src_z` | number | The point where it starts. |
| `dir_x`, `dir_y`, `dir_z` | number | Direction of the shot or attack. |
| `spread_x`, `spread_y`, `spread_z` | number | How far the shots scatter. |
| `distance` | number | Longest distance the shot travels. |
| `bullet_type` | integer | Number of the bullet kind. |
| `tracer_freq` | integer | A tracer is drawn for every this many bullets, 0 for none. |
| `damage` | integer | Amount of damage in health points. |
| `attacker` | integer | Entity number of the attacker who gets the credit. |

## on_fire_buckshots

A shotgun blast of pellets is fired.

```lua
hl.on_fire_buckshots(function(entity, shots, src_x, src_y, src_z, dir_x, dir_y, dir_z, spread_x, spread_y, spread_z, distance, tracer_freq, damage, attacker) end)
hl.on_post_fire_buckshots(function(entity, shots, src_x, src_y, src_z, dir_x, dir_y, dir_z, spread_x, spread_y, spread_z, distance, tracer_freq, damage, attacker) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `entity` | integer | Entity number of the shooter. Cannot be changed. |
| `shots` | integer | Number of bullets or pellets. |
| `src_x`, `src_y`, `src_z` | number | The point where it starts. |
| `dir_x`, `dir_y`, `dir_z` | number | Direction of the shot or attack. |
| `spread_x`, `spread_y`, `spread_z` | number | How far the shots scatter. |
| `distance` | number | Longest distance the shot travels. |
| `tracer_freq` | integer | A tracer is drawn for every this many bullets, 0 for none. |
| `damage` | integer | Amount of damage in health points. |
| `attacker` | integer | Entity number of the attacker who gets the credit. |

## on_fire_bullets3

A player's gun fires a bullet that can go through things.

```lua
hl.on_fire_bullets3(function(entity, src_x, src_y, src_z, dir_x, dir_y, dir_z, spread, distance, penetration, bullet_type, damage, range_modifier, attacker, pistol, shared_rand) end)
hl.on_post_fire_bullets3(function(entity, src_x, src_y, src_z, dir_x, dir_y, dir_z, spread, distance, penetration, bullet_type, damage, range_modifier, attacker, pistol, shared_rand, result_x, result_y, result_z) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `entity` | integer | Entity number of the shooter. Cannot be changed. |
| `src_x`, `src_y`, `src_z` | number | The point where it starts. |
| `dir_x`, `dir_y`, `dir_z` | number | Direction of the shot or attack. |
| `spread` | number | How far the shot scatters. |
| `distance` | number | Longest distance the shot travels. |
| `penetration` | integer | How many times the bullet may go through things. |
| `bullet_type` | integer | Number of the bullet kind. |
| `damage` | integer | Amount of damage in health points. |
| `range_modifier` | number | How much of the damage is left after a set distance. |
| `attacker` | integer | Entity number of the attacker who gets the credit. |
| `pistol` | boolean | Whether the shot comes from a pistol. |
| `shared_rand` | integer | Random seed shared with the client for the spread. |

**Answer** (three values, each number): The spread the shot used, as three numbers.

## on_is_penetrable_entity

The game asks whether a bullet can go on through what it hit. Answering false stops it.

```lua
hl.on_is_penetrable_entity(function(src_x, src_y, src_z, end_x, end_y, end_z, attacker, hit) end)
hl.on_post_is_penetrable_entity(function(src_x, src_y, src_z, end_x, end_y, end_z, attacker, hit, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `src_x`, `src_y`, `src_z` | number | The point where it starts. Cannot be changed. |
| `end_x`, `end_y`, `end_z` | number | The end point of the line. Cannot be changed. |
| `attacker` | integer | Entity number of the attacker who gets the credit. Cannot be changed. |
| `hit` | integer | Entity number of the thing that was hit. Cannot be changed. |

**Answer** (boolean): Whether the bullet goes on.

## on_clear_multi_damage

The stored hits of an attack are thrown away before new ones are collected.

```lua
hl.on_clear_multi_damage(function() end)
hl.on_post_clear_multi_damage(function() end)
```

## on_add_multi_damage

One hit is added to the damage that is collected for an entity.

```lua
hl.on_add_multi_damage(function(inflictor, entity, damage, bits) end)
hl.on_post_add_multi_damage(function(inflictor, entity, damage, bits) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `inflictor` | integer | Entity number of the thing that did the damage, such as a grenade or weapon. |
| `entity` | integer | Entity number of the entity that was hit. Cannot be changed. |
| `damage` | number | Amount of damage in health points. |
| `bits` | integer | Damage type as bit flags, such as 2 for bullet and 32 for fall. |

## on_apply_multi_damage

The collected damage is applied to the entity that was hit.

```lua
hl.on_apply_multi_damage(function(inflictor, attacker) end)
hl.on_post_apply_multi_damage(function(inflictor, attacker) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `inflictor` | integer | Entity number of the thing that did the damage, such as a grenade or weapon. |
| `attacker` | integer | Entity number of the attacker who gets the credit. |

## on_blood_color

The game asks what color an entity bleeds.

```lua
hl.on_blood_color(function(ent) end)
hl.on_post_blood_color(function(ent, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |

**Answer** (integer): Blood color: -1 none, 247 red, 195 yellow.

## on_trace_bleed

Blood marks are made behind an entity that was hit.

```lua
hl.on_trace_bleed(function(ent, damage, dir_x, dir_y, dir_z, bits) end)
hl.on_post_trace_bleed(function(ent, damage, dir_x, dir_y, dir_z, bits) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. Cannot be changed. |
| `damage` | number | Amount of damage in health points. |
| `dir_x`, `dir_y`, `dir_z` | number | Direction of the shot or attack. |
| `bits` | integer | Damage type as bit flags, such as 2 for bullet and 32 for fall. |

## on_spawn_head_gib

A head is thrown off a killed player or entity.

```lua
hl.on_spawn_head_gib(function(victim) end)
hl.on_post_spawn_head_gib(function(victim, result) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `victim` | integer | Entity number of the one who is hit or killed. Cannot be changed. |

**Answer** (integer?): Entity number of the head piece.

## on_spawn_random_gibs

Body pieces are thrown off a killed player or entity.

```lua
hl.on_spawn_random_gibs(function(victim, count, human) end)
hl.on_post_spawn_random_gibs(function(victim, count, human) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `victim` | integer | Entity number of the one who is hit or killed. Cannot be changed. |
| `count` | integer | Number of body pieces, 1 to 64 for the action. |
| `human` | boolean | Whether to use human body pieces. Cannot be changed. |

## on_gib_spawn

A new body piece gets its model.

```lua
hl.on_gib_spawn(function(gib, model) end)
hl.on_post_gib_spawn(function(gib, model) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `gib` | integer | Entity number of the body piece. Cannot be changed. |
| `model` | string | Path or name of the model. |

## on_gib_bounce_touch

A flying body piece bounces off something.

```lua
hl.on_gib_bounce_touch(function(gib, other) end)
hl.on_post_gib_bounce_touch(function(gib, other) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `gib` | integer | Entity number of the body piece. Cannot be changed. |
| `other` | integer | Entity number of the other entity. Cannot be changed. |

## on_gib_wait_till_land

A body piece checks whether it has landed.

```lua
hl.on_gib_wait_till_land(function(gib) end)
hl.on_post_gib_wait_till_land(function(gib) end)
```

| Argument | Type | Meaning |
| --- | --- | --- |
| `gib` | integer | Entity number of the body piece. Cannot be changed. |
