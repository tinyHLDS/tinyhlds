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
