<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Weapons and items

What players carry. Example: [Forbid a weapon](../mods/recipes.md#forbid-a-weapon). Guide: [The numbers of a weapon](../mods/events.md#the-numbers-of-a-weapon).

## weapons

```lua
hl.weapons(player: integer) -> integer[]
```

The weapons a player carries, in slot order.

## weapon

```lua
hl.weapon(player: integer, class: string?) -> integer?
```

The weapon of this class that the player carries; without a class, the one in hand. nil for none.

## give_item

```lua
hl.give_item(player: integer, item: string)
```

Gives a player an item, such as a weapon.

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. |
| `item` | string | Class name of the item, such as weapon_ak47. |

## strip_weapons

```lua
hl.strip_weapons(player: integer, remove_suit: boolean)
```

Takes all weapons from a player, and the armor suit if asked.

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. |
| `remove_suit` | boolean | Whether the armor suit is removed too. |

## set_ammo

```lua
hl.set_ammo(player: integer, ammo: string, count: integer)
```

Sets how much reserve ammo of a kind a player carries.

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. |
| `ammo` | string | Name of the ammo kind, such as 556Nato. |
| `count` | integer | Number of bullets in reserve. |

## set_clip

```lua
hl.set_clip(player: integer, weapon: string, count: integer)
```

Sets the bullets in the clip of a weapon the player holds. Only for weapons with a clip.

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. |
| `weapon` | string | Class name of the weapon. |
| `count` | integer | Number of bullets in the clip. |

## weapon_info

```lua
hl.weapon_info(which: integer|string) -> table?
```

A weapon by number, class name or buy alias: id, name, alias, cost, class and slot.

## item_info

```lua
hl.item_info(class: string, field: string) -> integer
```

Reads a number of a weapon class: clip, max_ammo, slot, position, flags or weight.

| Argument | Type | Meaning |
| --- | --- | --- |
| `class` | string | Class name of the weapon. |
| `field` | string | clip, max_ammo, slot, position, flags or weight. |

**Returns** the value of the asked weapon setting.

## set_item_info

```lua
hl.set_item_info(class: string, field: string, value: integer)
```

Changes a number of a weapon class until the map changes.

| Argument | Type | Meaning |
| --- | --- | --- |
| `class` | string | Class name of the weapon. |
| `field` | string | clip, max_ammo, slot, position, flags or weight. |
| `value` | integer | The value. |

## set_weapon_hud

```lua
hl.set_weapon_hud(player: integer, class: string, list: string)
```

Gives one player another HUD list for a weapon class: its icons, ammo sign and crosshair. It lasts until the player or the map changes.

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. |
| `class` | string | Class name of the weapon. |
| `list` | string | The list sprites/LIST.txt without its ending, such as mymod/rifle. Empty for the one of the class. |

## set_no_knives

```lua
hl.set_no_knives(on: boolean)
```

Players get no knife from now on.

## no_knives

```lua
hl.no_knives() -> boolean
```

Whether set_no_knives is on.

## create_weapon_box

```lua
hl.create_weapon_box(player: integer, item: integer, model: string, origin_x: number, origin_y: number, origin_z: number, angles_x: number, angles_y: number, angles_z: number, velocity_x: number, velocity_y: number, velocity_z: number, life: number, pack_ammo: boolean)
```

Creates a dropped weapon box holding a player's weapon.

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. |
| `item` | integer | Entity number of the weapon to put in the box. |
| `model` | string | Path or name of the model. |
| `origin_x`, `origin_y`, `origin_z` | number | Position in map units. |
| `angles_x`, `angles_y`, `angles_z` | number | Facing direction as pitch, yaw and roll in degrees. |
| `velocity_x`, `velocity_y`, `velocity_z` | number | Speed and direction in units per second. |
| `life` | number | Seconds before the box disappears. |
| `pack_ammo` | boolean | Whether reserve ammo goes into the box. |

## spawn_grenade

```lua
hl.spawn_grenade(weapon: string, owner: integer, origin_x: number, origin_y: number, origin_z: number, velocity_x: number, velocity_y: number, velocity_z: number, time: number)
```

Throws an HE, flashbang or smoke grenade.

| Argument | Type | Meaning |
| --- | --- | --- |
| `weapon` | string | Class name of the weapon. |
| `owner` | integer | Entity number of the owner. |
| `origin_x`, `origin_y`, `origin_z` | number | Position in map units. |
| `velocity_x`, `velocity_y`, `velocity_z` | number | Speed and direction in units per second. |
| `time` | number | Seconds until the grenade explodes. |

## plant_bomb

```lua
hl.plant_bomb(owner: integer, origin_x: number, origin_y: number, origin_z: number, angles_x: number, angles_y: number, angles_z: number)
```

Places a planted bomb at a position.

| Argument | Type | Meaning |
| --- | --- | --- |
| `owner` | integer | Entity number of the owner. |
| `origin_x`, `origin_y`, `origin_z` | number | Position in map units. |
| `angles_x`, `angles_y`, `angles_z` | number | Facing direction as pitch, yaw and roll in degrees. |
