<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Admins and rights

Who may do what, bans and who a player is. Guides: [Commands, rights and settings](../mods/commands.md) and [Admins](../server/admins.md).

## rights

```lua
hl.rights(player: integer) -> string[]
```

The rights of a player.

## has_right

```lua
hl.has_right(player: integer, right: string) -> boolean
```

Whether the player has the right.

## add_right

```lua
hl.add_right(player: integer, right: string)
```

Give a connected player a right until they leave.

## remove_right

```lua
hl.remove_right(player: integer, right: string)
```

Take a right from a connected player until they leave.

## admins

```lua
hl.admins() -> table[]
```

The entries in force: steam_id, ip, player_name or tag, group, can, and password (true or false).

## add_admin

```lua
hl.add_admin(entry: table)
```

Add an entry as in admins.toml, until the map's plugins are loaded again.

## clear_admins

```lua
hl.clear_admins()
```

Drop the entries a script added.

## set_admin_source

```lua
hl.set_admin_source(list: table[]?, options: {with_file: boolean?}?)
```

Entries that take the place of admins.toml, such as from a database; with_file keeps the entries of the file too. nil gives the file back.

## log_admin

```lua
hl.log_admin(admin: integer, what: string, ...: any)
```

A line of the admin log: who, then what. Each value is cleaned of quotes and control bytes.

## identity

```lua
hl.identity(player: integer) -> table?
```

Who a player is: kind (as identity.toml names it, 'steam' or 'hltv' without that file), protocol (47 or 48) and confirmed (Steam approved the id). Never trust an id for anything that matters unless confirmed is true. nil for a bot and for no client. Example: local who = [`hl.identity`](rights.md#identity)(p); if who and who.confirmed then end

## ban

```lua
hl.ban(who: integer|string, options: table?) -> boolean
```

Ban a player, a SteamID or an address: minutes (0 for ever), reason, ip=true, by. Uses the server's ban lists and logs it.

## kick

```lua
hl.kick(player: integer, reason: string?, by: integer?)
```

Drop a player and log it.

## filter_user

```lua
hl.filter_user(id: string) -> integer
```

Checks whether the ban list filters a player ID.

| Argument | Type | Meaning |
| --- | --- | --- |
| `id` | string | The ID string, such as STEAM_0:1:2. |

**Returns** 1 if the ban list filters the ID, else 0.
