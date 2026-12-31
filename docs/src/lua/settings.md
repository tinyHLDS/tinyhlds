<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Server settings

Server variables (cvars) and the settings strings of server and players. Guide: [Server settings](../mods/actions.md#server-settings).

## cvar

```lua
hl.cvar(spec: table) -> table
```

Make a server setting: name, default, min, max, help, protected. The result has get, number, bool and set. A value the setting has stays.

## get_cvar

```lua
hl.get_cvar(name: string) -> string?
```

A setting as text, nil when there is none.

## cvar_number

```lua
hl.cvar_number(name: string) -> number
```

A setting as a number.

## cvar_bool

```lua
hl.cvar_bool(name: string) -> boolean
```

A setting as yes or no.

## set_cvar

```lua
hl.set_cvar(name: string, value: any) -> boolean
```

Write a setting. False when there is none.

## cvar_exists

```lua
hl.cvar_exists(name: string) -> boolean
```

Whether there is a setting of this name.

## cvars

```lua
hl.cvars(plugin: string?) -> table[]
```

The settings plugins made: name, value, default, help, plugin, min, max.

## cvar_flags

```lua
hl.cvar_flags(name: string) -> integer?
```

The flags of a setting.

## set_cvar_flags

```lua
hl.set_cvar_flags(name: string, flags: integer) -> boolean
```

Write the flags of a setting.

## cvar_bounds

```lua
hl.cvar_bounds(name: string) -> number?, number?
```

The least and the most a setting holds.

## set_cvar_bounds

```lua
hl.set_cvar_bounds(name: string, min: number?, max: number?) -> boolean
```

Hold a setting between two values; nil for no limit.

## cvar_secrecy

```lua
hl.cvar_secrecy(name: string) -> string?
```

Whether a setting is safe to show and change: "secret" for a password, a key or one that names a file, folder or download place (ask the highest right, never show it), "rights" for one that decides who has rights, else nil.

## add_cvar_listener

```lua
hl.add_cvar_listener(name: string, handler: fun(name: string, old: string, new: string)) -> integer
```

Call handler after a server setting changes.

## remove_cvar_listener

```lua
hl.remove_cvar_listener(id: integer) -> boolean
```

Stop a cvar listener.

## query_cvar

```lua
hl.query_cvar(player: integer, name: string, handler: fun(player: integer, name: string, value: string?)) -> boolean
```

Ask a player's game for a setting. The value is text from the player, nil when they leave or do not answer.

## next_cvar

```lua
hl.next_cvar(after: string) -> string
```

Gets the server variable after a name, in name order.

| Argument | Type | Meaning |
| --- | --- | --- |
| `after` | string | The name to start after, or an empty string for the first one. |

**Returns** the next variable name, or empty at the end.

## get_localinfo

```lua
hl.get_localinfo(key: string) -> string
```

A value of localinfo, empty when unset.

## set_info_value

```lua
hl.set_info_value(buffer: string, player: integer, key: string, value: string) -> integer
```

Sets one value in the server, local or player settings string.

| Argument | Type | Meaning |
| --- | --- | --- |
| `buffer` | string | Which settings string: serverinfo, localinfo or userinfo. |
| `player` | integer | Player number (slot), from 1. |
| `key` | string | Name of the setting. |
| `value` | string | The value. |

**Returns** 1 if the value was set, 0 if refused.

## info_buffer

```lua
hl.info_buffer(buffer: string, player: integer) -> string
```

Gets a whole settings string.

| Argument | Type | Meaning |
| --- | --- | --- |
| `buffer` | string | Which settings string: serverinfo, localinfo or userinfo. |
| `player` | integer | Player number (slot), from 1. |

**Returns** the whole settings string.

## info_buffer_size

```lua
hl.info_buffer_size(buffer: string) -> integer
```

Gets the largest size of a settings string.

| Argument | Type | Meaning |
| --- | --- | --- |
| `buffer` | string | Which settings string: serverinfo, localinfo or userinfo. |

**Returns** the largest size of the settings string.

## set_movevars

```lua
hl.set_movevars()
```

Reads the movement settings again and sends them to clients.
