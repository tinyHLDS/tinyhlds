# tinyhlds

tinyhlds is a dedicated server for Counter-Strike 1.6, written in Rust. Players join it with
the normal game, and it plays like the server you know: same movement, same weapons, same
rounds, same bots. It starts with the same options and reads the same `server.cfg` and maps.

What you get on top:

- **One program.** The engine, the game and the plugin system are one file. There is nothing
  else to install.
- **Ready plugins.** Admins, votes, menus, statistics, map voting, deathmatch and more come
  with it, and each has a settings file.
- **Mods in Lua.** Save a script and reload it while the server runs. A mistake in a script
  is a line in the log, not a crash.
- **Light.** With 32 players it uses about a fifth of one processor core and 67 MB of memory
  ([how this was measured](contributing/speed.md)).

## Where to go

| You want to | Read |
|---|---|
| run a server | [Install and start](start/install.md) |
| set up admins and plugins | [Add-ons](server/addons.md) |
| write a mod | [Set up and write your first script](mods/setup.md) |
| look up a function or an event | [Lua API](lua/index.md) |
| change tinyhlds itself | [Build from source](contributing/building.md) |

tinyhlds holds no files of the game. You need a copy of the Counter-Strike 1.6 server files,
which Steam gives away for free. It is not made or endorsed by Valve.
