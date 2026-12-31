# Set up and write your first script

A mod is a Lua script on your server. Players need nothing extra. You need a running server
([Install and start](../start/install.md)) and a text editor.

## Your first script

Make the folder `cstrike/addons/th/scripting/welcome` and save this in it as `welcome.lua`:

<!-- example: welcome | expect: welcomed player -->
```lua
hl.on_post_player_spawn(function(player)
  hl.chat(player, "Welcome to the server!")
  hl.log("welcomed player " .. player)
end)
```

Type `th load welcome` in the server console and join the server: the text greets you at
every spawn.

Everything the server offers is in the `hl` table. `hl.on_post_player_spawn` runs your
function each time a player has spawned. A player is a number from 1 to `hl.max_clients()`.
`hl.log` writes a line to the server log.

## Change it while the server runs

Edit the file, save it, and type `th reload welcome`. The new version takes over at once. If
it has a mistake, the console names the file and the line, and the old version keeps running.

`th plugins` shows whether your plugin runs. Mistakes are also in `addons/th/logs/errors.log`.

A bot is enough to test most things: type `bot_join_after_player 0`, then `bot_add`
([Bots](../start/bots.md)).

## Help from your editor

The file `hl.d.lua` (in `modding/types` of a release, `plugins/scripts/types` of the source)
describes every function and event. With it your editor completes names, shows what they do and
marks mistakes.

1. Install [Visual Studio Code](https://code.visualstudio.com) and its extension "Lua" by
   sumneko.
2. Open the folder `cstrike/addons/th/scripting` in it.
3. Save this there as `.luarc.json`, with the path of your `types` folder:

```json
{
  "runtime.version": "LuaJIT",
  "workspace.library": ["path/to/modding/types"]
}
```

Do not copy `hl.d.lua` into a plugin's folder. The server never needs it.

## New to Lua?

Lua takes an evening to learn. [Programming in Lua](https://www.lua.org/pil/contents.html)
covers the language; the first six chapters are enough to start. The server runs LuaJIT, which is Lua 5.1.

## Next

1. [Events](events.md): react to a step of the game, change it or stop it.
2. [Actions](actions.md): make something happen, and read and write data.
3. [Plugins in addons/th](plugin-folder.md): settings, several files and the life of a plugin.
4. [Commands, rights and settings](commands.md) and
   [players, texts and menus](players.md).
5. [Ready mods](examples.md): three small games to read and change.

Every example of this guide runs in the tests of tinyhlds, so each one works as it stands.
