# Checking players' files

`addons/th/configs/filecheck.toml` names files of a player's game, and the server command to
run when a player's copy is not what you expect. It is off until you write `enabled = true`,
and the server reads it at its start and at each map start.

```toml
enabled = true

[[check]]
file = "sound/misc/example.wav"
hash = "0123456789abcdef0123456789abcdef"   # this copy is fine
ignore = true

[[check]]
file = "sound/misc/example.wav"
hash = "unknown"                            # any other copy
command = "kick [userid] wrong file"
stop = true

[[check]]
file = "../example.dll"                     # a path beside the game folder
hash = "missing"
command = "echo [name] [steamid] has no [file_name]"
```

| Key | Meaning |
| --- | --- |
| `file` | The path from the game folder, at most 63 bytes. It may start with `../`. |
| `hash` | The first 8 to 32 hex digits of the MD5 of one copy (`md5sum file`; the first 8 count), `"missing"` or `"unknown"`. |
| `command` | The server command. It must not start with `[name]`. |
| `ignore` | This copy is a good one: `"unknown"` checks after it pass over it. No command. |
| `stop` | When this check matches, no check after it runs for this player. |

In a command, `[name]`, `[userid]` (as `#12`), `[id]` (the slot), `[steamid]`, `[ip]`,
`[file_name]`, `[file_md5hash]` and `[file_hash]` (the same with its bytes in reverse order)
are replaced. A player chooses his name, so quotes, semicolons, line breaks, `%` and `//`
in it are replaced, and a command is cut after 254 bytes.

**When it happens.** The client answers for the files while it loads the map, and the
commands run when it spawns: file by file in the order of the list, and the checks of a file
in their order. A player is asked even with `mp_consistency 0`; the game's own files are then
not compared, as before. HLTV and bots are not asked. A client that does not answer cannot
spawn.

**What it cannot do.** The answer comes from the player's computer, so a changed client can
send any hash it likes. A client answers for a file that it does not have with the answer
before it, so two files next to each other in the list with the same content look like a
missing one. An `ignore` check counts as matched whatever the answer is, so `stop` on it
ends the checks for every player.

**Scripts.** `hl.on_file_response(player, file, hash)` hears each answer (`hl.BLOCK` leaves
it unmatched), `hl.on_file_check_command(player, file, hash, command)` each command before
it runs (`hl.BLOCK` stops it), and `hl.on_file_checks_done(player)` comes before them. `hash`
is a number: `("%08x"):format(hash)` gives the first 8 digits of the MD5.

**An old list.** `scripts/filecheck_import.py` turns a list with lines of the form
`"path" hash "command" BREAK|IGNORE` into this file:

```sh
python3 scripts/filecheck_import.py old.ini > cstrike/addons/th/configs/filecheck.toml
```
