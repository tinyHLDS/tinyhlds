<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Map, round and server

Guide: [The map cycle](../mods/commands.md#the-map-cycle).

## map_name

```lua
hl.map_name() -> string
```

The map that runs or loads.

## game_name

```lua
hl.game_name() -> string
```

The game folder's name. Only for a plugin in addons/th.

## is_map_valid

```lua
hl.is_map_valid(name: string) -> boolean
```

Whether the map can be loaded.

## map_cycle

```lua
hl.map_cycle() -> table[]
```

The maps of mapcyclefile in order, as read at the map's start: map, and min and max players (0: none).

## change_level

```lua
hl.change_level(name: string)
```

Changes to another map.

## end_round

```lua
hl.end_round(winner: string)
```

Ends the round with a winner or a draw.

| Argument | Type | Meaning |
| --- | --- | --- |
| `winner` | string | Who wins: ct, t or draw. |

## restart_round

```lua
hl.restart_round(delay: number)
```

Starts the next round after a delay.

| Argument | Type | Meaning |
| --- | --- | --- |
| `delay` | number | Seconds until the next round starts. |

## set_round_time

```lua
hl.set_round_time(seconds: integer)
```

Sets the seconds left on the round timer.

| Argument | Type | Meaning |
| --- | --- | --- |
| `seconds` | integer | Seconds left on the round timer, 0 to 3600. |

## set_pause

```lua
hl.set_pause(paused: boolean)
```

Pauses or unpauses the game.

| Argument | Type | Meaning |
| --- | --- | --- |
| `paused` | boolean | Whether the game is paused. |

## secure

```lua
hl.secure() -> integer
```

Asks whether the server has Steam protection.

**Returns** always 0, as there is no Steam protection.

## build_number

```lua
hl.build_number() -> integer
```

Gets the build number of the server.

**Returns** the build number of the server.

## client_fallback

```lua
hl.client_fallback() -> string
```

Gets the client fallback setting, which is always empty.

**Returns** always empty.

## check_challenge

```lua
hl.check_challenge(address: string, challenge: integer) -> integer
```

Checks whether a challenge number belongs to an address.

| Argument | Type | Meaning |
| --- | --- | --- |
| `address` | string | The network address, such as a.b.c.d. |
| `challenge` | integer | The challenge number to check. |

**Returns** 1 if the challenge matches, else 0.
