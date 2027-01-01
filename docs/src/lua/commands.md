<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Commands

Your own commands, and commands you send. Guide: [Commands, rights and settings](../mods/commands.md).

## command

```lua
hl.command(spec: table)
```

Make a command: name, right, help, usage, places ({'console','chat','server'}), plain, args_min and run(player, args). Player 0 is the server console. A plugin of addons/th only.

## commands

```lua
hl.commands(place: string?) -> table
```

The commands of all plugins: name, right, help, usage and plugin.

## reply

```lua
hl.reply(player: integer, text: string)
```

Answer a command, in the player's console or on the server's.

## find_target

```lua
hl.find_target(admin: integer, text: string, options: table?) -> integer[]?, string?
```

The players a text names: part of a name, #userid, a SteamID, or with multiple=true also @all, @t, @ct, @spec, @alive, @dead, @me. A text in the form of an address matches no name. Options: alive, dead, bots, ignore_immunity, quiet. nil and why when there is nobody.

## show_activity

```lua
hl.show_activity(admin: integer, text: string, ...: any)
```

Tell everybody what an admin did, as a phrase key or text. The setting th_show_activity, else th.toml show_activity: 'name', 'anonymous' or 'off'.

## server_command

```lua
hl.server_command(name: string, ...: any)
```

Queue a server command with these arguments.

## server_exec

```lua
hl.server_exec()
```

Run the queued server commands now, where the server can.

## client_command

```lua
hl.client_command(player: integer, name: string, ...: any)
```

Send a command to the player's game.

## fake_command

```lua
hl.fake_command(player: integer, name: string, ...: any) -> boolean
```

Run a command as if the player typed it.

## cmd_argc

```lua
hl.cmd_argc(line: string) -> integer
```

Counts the words in a command line.

| Argument | Type | Meaning |
| --- | --- | --- |
| `line` | string | The command line text. |

**Returns** the number of words.

## cmd_argv

```lua
hl.cmd_argv(line: string, index: integer) -> string
```

Gets one word of a command line.

| Argument | Type | Meaning |
| --- | --- | --- |
| `line` | string | The command line text. |
| `index` | integer | Word position, counted from 0. |

**Returns** the word at that position, or an empty string.

## remove_command

```lua
hl.remove_command(name: string)
```

Removes a console command.

| Argument | Type | Meaning |
| --- | --- | --- |
| `name` | string | The command word. |

## command_matches

```lua
hl.command_matches(prefix: string) -> string
```

Lists the commands and variables that start with a text.

| Argument | Type | Meaning |
| --- | --- | --- |
| `prefix` | string | Start of the names to match. |

**Returns** the matching names, one per line.

## next_command

```lua
hl.next_command(after: string) -> string
```

Gets the command after a name, in name order.

| Argument | Type | Meaning |
| --- | --- | --- |
| `after` | string | The name to start after, or an empty string for the first one. |

**Returns** the next command name, or empty at the end.
