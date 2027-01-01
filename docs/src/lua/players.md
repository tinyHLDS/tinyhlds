<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Players

Find players, read about them and change them. Guide: [Players, texts, menus and languages](../mods/players.md).

## players

```lua
hl.players(filter: table?, into: table?) -> integer[]
```

The players in game. Filter: alive, team, bot, hltv, name, part (of a name), steam_id, ip, userid, and connecting=true for those still joining. With a list `into`, that one is written over and returned, and no new one is made.

## player_info

```lua
hl.player_info(player: integer) -> table?
```

player, userid, name, steam_id, ip, port, ping, loss, time (seconds since the connect), bot, hltv, state ('connecting' or 'playing'), team ('t', 'ct' or 'spectator') and alive. nil for no client.

## max_clients

```lua
hl.max_clients() -> integer
```

The number of player slots.

## userid

```lua
hl.userid(player: integer) -> integer?
```

The userid of who has this number now; nil when nobody has it. Cheaper than [`hl.player_info`](players.md#player_info).

## user_info

```lua
hl.user_info(player: integer, key: string) -> string
```

A key of the client's setinfo.

## set_user_info

```lua
hl.set_user_info(player: integer, key: string, value: string)
```

Set a key of a client's info. A key that starts with \* cannot be set.

## update_user_info

```lua
hl.update_user_info(slot: integer)
```

Sends a player's information to the clients again.

| Argument | Type | Meaning |
| --- | --- | --- |
| `slot` | integer | Player number (slot). |

## attacker

```lua
hl.attacker(player: integer) -> integer?, integer?, integer?
```

Who or what hurt the player last, the attacker's weapon and the hit group.

## aim

```lua
hl.aim(player: integer) -> table?
```

What the player looks at: entity (0 is the world), x, y, z, hitgroup and distance.

## set_health

```lua
hl.set_health(ent: integer, health: number)
```

Sets the health of an entity. The value must be 1 or more.

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `health` | number | Amount of health points. |

## set_armor

```lua
hl.set_armor(player: integer, armor: integer, helmet: boolean)
```

Sets a player's armor and helmet.

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. |
| `armor` | integer | Amount of armor points. |
| `helmet` | boolean | Whether the armor includes a helmet. |

## set_money

```lua
hl.set_money(player: integer, amount: integer)
```

Sets a player's money.

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. |
| `amount` | integer | Amount of money. |

## give_money

```lua
hl.give_money(player: integer, amount: integer)
```

Adds to a player's money.

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. |
| `amount` | integer | Amount of money. |

## set_team

```lua
hl.set_team(player: integer, team: string)
```

Moves a player to the Terrorists, the CTs or the spectators.

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. |
| `team` | string | Team name: ct, t or spectator. |

## set_player_model

```lua
hl.set_player_model(player: integer, model: string)
```

Changes the look of a player until the next spawn.

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. |
| `model` | string | Name of the player model, such as leet. |

## respawn

```lua
hl.respawn(player: integer)
```

Spawns a dead player again.

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. |

## kill

```lua
hl.kill(player: integer)
```

Kills a player.

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. |

## slap

```lua
hl.slap(player: integer, damage: integer?, by: integer?) -> boolean
```

Push a player and take health; kills at 0. Logged. False for a dead player.

## slay

```lua
hl.slay(player: integer, by: integer?)
```

Kill a player and log it.

## damage

```lua
hl.damage(victim: integer, inflictor: integer, attacker: integer, damage: number, bits: integer)
```

Deals damage to a victim.

| Argument | Type | Meaning |
| --- | --- | --- |
| `victim` | integer | Entity number of the one who is hit or killed. |
| `inflictor` | integer | Entity number of the thing that did the damage, such as a grenade or weapon. |
| `attacker` | integer | Entity number of the attacker who gets the credit. |
| `damage` | number | Amount of damage in health points. |
| `bits` | integer | Damage type as bit flags, such as 2 for bullet and 32 for fall. |

## freeze

```lua
hl.freeze(player: integer, frozen: boolean)
```

Freezes or unfreezes a player.

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. |
| `frozen` | boolean | Whether the player is frozen. |

## drop_client

```lua
hl.drop_client(slot: integer, reason: string)
```

Disconnects a client with a reason.

| Argument | Type | Meaning |
| --- | --- | --- |
| `slot` | integer | Player number (slot). |
| `reason` | string | Text that says why. |

## on_floor

```lua
hl.on_floor(ent: integer) -> boolean
```

Whether all of its box stands on something.
