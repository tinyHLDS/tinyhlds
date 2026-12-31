# How it is built

tinyhlds does what the original server does, so players, plugins and maps find what they expect.
Many comments name the function of the original that a piece of code follows, such as
`CBasePlayer::TakeDamage`. [What is different](../server/differences.md) lists the exceptions.

## The parts

```text
crates/
  tinyhlds             the program: start options, console, wiring
  tinyhlds-ffi         the server as a C library, for apps
  gs-engine            clients, joining, world, physics, settings, files
  gs-cstrike           players, weapons, rules, map entities, bots
  gs-pm                player movement
  gs-bsp, gs-studio    maps and models: traces, visibility, hitboxes
  gs-proto             packets: bits, deltas, checksums; no input or output
  gs-nav               the map knowledge of bots and hostages
  gs-hooks             the border between engine, game and plugins
  gs-mod               the plugin host, for Rust and C plugins
  gs-script            Lua plugins and everything in the hl table
  tinyhlds-plugin-api  the C interface (include/tinyhlds_plugin.h)
  gs-steam             the connection to Steam
  gs-identity          who a player is
  gs-voice             voice conversion
  luajit-sys           LuaJIT
hooks.toml             every event of the engine and the game
gamedata.toml          every value a plugin can read and write
lua/bots/              the decisions of the bots
plugins/th/            the ready plugins
dist/                  other files that a release ships
```

The engine and the game do not know each other. Both sides speak through two traits in
`gs-hooks`, `EngineApi` and `GameDll`, which mirror the interface of the original.

## Threads

- **The game thread** runs everything that decides something: movement, shots, rules and
  plugins. One thread keeps the order of the original, so the results are the same.
- **The network thread** reads packets and answers server queries, so a flood of queries does
  not take time from the game.
- **The send workers** build each player's update from the finished frame. They only read.
- **Slow work** has its own threads: voice, Steam, databases, files and connections of
  plugins. A result comes back at a fixed point of a later frame.

## Events

`hooks.toml` has one row for every step a plugin can watch. The build makes a typed chain from
each row, for Rust, C and Lua at once, so an event that exists for one exists for all (a few
exceptions are named in [Plugins in C and Rust](../mods/native.md)). A step with no listener
costs one check.

A plugin cannot change the game while the game is in the middle of a step. What it asks for is
queued and done at a fixed point of the frame. This is why an action "happens a moment later".

## When a plugin is slow or broken

Each call into a script has a time limit, and each plugin's time is counted. A script that takes
too long is stopped and paused, with a line in the log. A mistake ends that one call only.

## Rules for the code

- Data from outside (packets, maps, models, configs) is checked where it comes in. Damaged data
  is refused and never stops the server. `scripts/fuzz.sh` tries.
- `unsafe` is for LuaJIT, C libraries and system calls. Each block says why it is sound.
- A behaviour that differs from the original on purpose has its reason next to the code. One that
  the owner of a server can notice is in [What is different](../server/differences.md).
