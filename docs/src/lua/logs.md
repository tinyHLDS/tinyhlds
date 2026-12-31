<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Logs

Guide: [Messages and the game log](../mods/messages.md).

## log

```lua
hl.log(text: string)
```

A line in the server log.

## log_message

```lua
hl.log_message(text: string)
```

A line in the game's server log.

## log_error

```lua
hl.log_error(text: string)
```

An error line in the log.

## log_file

```lua
hl.log_file(name: string, text: string)
```

A line in addons/th/logs/name.log. Only for a plugin in addons/th.

## server_print

```lua
hl.server_print(text: string)
```

A line on the server console.

## parse_log_player

```lua
hl.parse_log_player(text: string) -> table?
```

The name, userid, auth, team and player of a "name&lt;userid>&lt;auth>&lt;team>" of a log line.
