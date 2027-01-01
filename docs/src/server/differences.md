# What is different

tinyhlds behaves like the original server: the same start options, settings, commands, maps and
game rules. These are the differences that you can notice.

## On every server

- **The frame rate is exact.** With `+sys_ticrate 1000` the server makes 1000 frames a second. The
  original makes fewer than you ask for. `--hlds-timing` brings its frame times back
  ([Start options](../start/options.md)).
- **`+maxfps` is new.** It sets the frame rate and beats `sys_ticrate`.
- **Steam is off until you set it up.** Without `steam.toml` no player is checked with Steam and
  the server is not in the server list ([Steam](steam.md)).
- **Mistakes in a map or a plugin do not end the server.** A damaged model, a wrong size or a
  sound out of range ends the original. tinyhlds writes the same text to the console and goes on.
  When a map cannot be loaded, the old one stays.
- **The release is shown.** `status`, `server`, `serverstatus`, `meta` and `meta info` show the
  release that runs, such as `tinyhlds v2026.12.31`, in the server console and in the console of
  a player. In `status` it stands at the end of the version line
  ([Commands](commands.md#which-release-runs)).
- **Chat is plain text.** A `#` or `%` that a player types is shown in its wide form, so it
  cannot turn into another text on the screens of the others. Invisible characters at the ends go,
  and a long line never ends inside a letter. `sv_safe_chat 0` brings the original back.
- **Shots hit what the shooter sees.** The original moves a target back to where the shooter saw it,
  but with still legs and its present animation and size. Here all of these are those of the
  shooter's screen. The original also stops moving targets back for a moment when one packet is
  more than 0.2 s late; this does not. `sv_drawn_hitboxes 0` brings the original back.
- **The server log is complete after a crash.** The original loses its last lines.

## With some settings

- **Random spawns** (`mp_randomspawn 1`) use other places: firm, level ground with room to stand,
  far from each other. The map needs a `.nav` file.
- **`-netthread` does nothing.** The network has its own thread anyway.
- **`-pingboost`** counts only with `--hlds-timing`.

## On Windows

- `-reuse` and `-tos` do nothing.
- The error texts of the network are the ones of Windows.
- A file name that Windows reads in its own way, such as `CON` or `a:b`, counts as missing.
