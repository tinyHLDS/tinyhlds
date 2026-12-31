# tinyhlds

A dedicated server for Counter-Strike 1.6, written in Rust. It plays like the server you know,
with bots, many fixes, and ready plugins and mods in Lua.

**[Documentation](https://tinyhlds.github.io/tinyhlds/)** ·
[Install](https://tinyhlds.github.io/tinyhlds/start/install/) ·
[Write a mod](https://tinyhlds.github.io/tinyhlds/mods/setup/) ·
[Lua API](https://tinyhlds.github.io/tinyhlds/lua/) ·
[Releases](https://github.com/tinyHLDS/tinyhlds/releases)

## Start a server

1. Get the free game files of the Counter-Strike 1.6 server
   ([how](https://tinyhlds.github.io/tinyhlds/start/install/)).
2. Unpack a [release](https://github.com/tinyHLDS/tinyhlds/releases) and copy `tinyhlds` and
   `cstrike` into the server folder.
3. Start it with the options of `hlds_linux`:

```sh
./tinyhlds -game cstrike +ip 192.168.1.10 -port 27015 -maxplayers 16 +map de_dust2
```

Without `+ip` it listens on every address of the computer.

## Write a mod

Save this as `cstrike/addons/th/scripting/welcome/welcome.lua` and type `th load welcome` in
the server console:

```lua
hl.on_post_player_spawn(function(player)
  hl.chat(player, "Welcome to the server!")
end)
```

After a change, `th reload welcome` loads it into the running server.

## Build it

```sh
cargo build --release -p tinyhlds
```

[Build from source](https://tinyhlds.github.io/tinyhlds/contributing/building/) has the
other systems and options, and [CONTRIBUTING.md](CONTRIBUTING.md) how to help.

## License

MIT, with a limit that comes from Valve's Half-Life SDK: free to use, change and share, but not
to sell. [License](https://tinyhlds.github.io/tinyhlds/contributing/licensing/) explains
it, and [NOTICE.md](NOTICE.md) has the texts.

This repository holds no files of the game. tinyhlds is not made or endorsed by Valve.
