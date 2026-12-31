# Install and start

You need the free server files of Counter-Strike 1.6 and one tinyhlds download. It takes a
few minutes.

## 1. Get the game files

Install [SteamCMD](https://developer.valvesoftware.com/wiki/SteamCMD) and run:

```sh
steamcmd +force_install_dir ~/hlds +login anonymous +app_set_config 90 mod cstrike +app_update 90 validate +quit
```

Run it again until it says that app 90 is fully installed: it often stops early the first
time. The folder then holds `cstrike` and `valve`. If you already run a server, use its
folder.

## 2. Add tinyhlds

Download the archive for your system from the
[releases page](https://github.com/tinyHLDS/tinyhlds/releases), unpack it, and copy
`tinyhlds` (`tinyhlds.exe` on Windows) and the `cstrike` folder into the server folder. The
archive has these parts:

| Part | What it is |
|---|---|
| `tinyhlds` | the server |
| `cstrike/addons/th` | the ready plugins |
| `cstrike/game.cfg`, `game_init.cfg`, `BotProfile.db` | game settings and the bots |
| `modding` | examples, editor help and the C header, for writing mods |

You can also [build it yourself](../contributing/building.md).

## 3. Start it

Linux:

```sh
cd ~/hlds
./tinyhlds -game cstrike +ip 192.168.1.10 -port 27015 -maxplayers 16 +map de_dust2
```

Windows, in a terminal in the server folder:

```bat
tinyhlds.exe -game cstrike +ip 192.168.1.10 -port 27015 -maxplayers 16 +map de_dust2
```

Put your computer's address after `+ip`. Without `+ip` the server listens on every address
of the computer; with `+ip 127.0.0.1` only you can join. Players from outside need UDP port
27015 open.

In the game, open the console and type `connect 192.168.1.10:27015`.

The server console takes commands while it runs: `status` shows the release and
the players, `th plugins` the plugins, `quit` stops the server.

## 4. Make yourself an admin

The first start writes the settings files to `cstrike/addons/th/configs`. Open `admins.toml`
there and follow [Admins](../server/admins.md).

## 5. Your own settings

Put them in `cstrike/server.cfg`, one per line, and add this line:

```
mapchangecfgfile server.cfg
```

`game.cfg` runs again on every map and sets some settings back, such as `mp_timelimit` and
`sv_alltalk`. `server.cfg` runs only at the start. With this line it also runs after every
map change, so your values win.

## In place of an existing server

The options are the ones of `hlds_linux`, so most tools need one changed line:

- **LinuxGSM:** copy `tinyhlds` to `serverfiles/` and set `executable="./tinyhlds"` in the
  server's config.
- **hlds_run:** add `-binary ./tinyhlds` to the start line.

Older plugins made for other plugin systems do not run on tinyhlds.
[Bringing your scripts over](../mods/moving-over.md) shows how to rewrite one.

## Update

Stop the server, copy the new `tinyhlds` and `cstrike/addons/th` over the old ones, and start
it again. The archive holds none of the settings files in `configs`, so yours stay as they
are. Leave `game.cfg`, `game_init.cfg` and `BotProfile.db` out if you changed them. If you
edited a ready plugin, keep your copy under another name, or the update replaces it.

Type `status` in the server console: the end of the version line shows the release that runs, such
as `tinyhlds v2026.12.31` ([more](../server/commands.md#which-release-runs)).
