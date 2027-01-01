<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Damage

Explosions, hit zones and gore. Examples: [A stronger gun](../mods/recipes.md#a-stronger-gun-with-a-laser) and [Spawn protection](../mods/recipes.md#spawn-protection-with-a-glow).

## radius_damage

```lua
hl.radius_damage(origin_x: number, origin_y: number, origin_z: number, inflictor: integer, attacker: integer, damage: number, bits: integer)
```

Damages everything around a point, like an explosion.

| Argument | Type | Meaning |
| --- | --- | --- |
| `origin_x`, `origin_y`, `origin_z` | number | Position in map units. |
| `inflictor` | integer | Entity number of the thing that did the damage, such as a grenade or weapon. |
| `attacker` | integer | Entity number of the attacker who gets the credit. |
| `damage` | number | Amount of damage in health points. |
| `bits` | integer | Kind of damage: bits of hl.DMG. |

## clear_multi_damage

```lua
hl.clear_multi_damage()
```

Throws away the damage that is collected so far.

## add_multi_damage

```lua
hl.add_multi_damage(inflictor: integer, victim: integer, damage: number, bits: integer)
```

Adds one hit to the collected damage of a victim.

| Argument | Type | Meaning |
| --- | --- | --- |
| `inflictor` | integer | Entity number of the thing that did the damage, such as a grenade or weapon. |
| `victim` | integer | Entity number of the one who is hit or killed. |
| `damage` | number | Amount of damage in health points. |
| `bits` | integer | Kind of damage: bits of hl.DMG. |

## apply_multi_damage

```lua
hl.apply_multi_damage(inflictor: integer, attacker: integer)
```

Applies the collected damage.

| Argument | Type | Meaning |
| --- | --- | --- |
| `inflictor` | integer | Entity number of the thing that did the damage, such as a grenade or weapon. |
| `attacker` | integer | Entity number of the attacker who gets the credit. |

## set_hit_zones

```lua
hl.set_hit_zones(attacker: integer, victim: integer, mask: integer?)
```

Which hit groups an attacker can hit on a victim, a bit each (1 generic, 2 head, 4 chest, 8 stomach, 16 and 32 arms, 64 and 128 legs). 0 stands for every player, nil takes the setting back.

## hit_zones

```lua
hl.hit_zones(attacker: integer, victim: integer) -> integer
```

The bits set_hit_zones set.

## spawn_head_gib

```lua
hl.spawn_head_gib(victim: integer)
```

Throws a head piece from a victim.

| Argument | Type | Meaning |
| --- | --- | --- |
| `victim` | integer | Entity number of the one who is hit or killed. |

## spawn_random_gibs

```lua
hl.spawn_random_gibs(victim: integer, count: integer)
```

Throws random body pieces from a victim.

| Argument | Type | Meaning |
| --- | --- | --- |
| `victim` | integer | Entity number of the one who is hit or killed. |
| `count` | integer | Number of body pieces, 1 to 64 for the action. |
