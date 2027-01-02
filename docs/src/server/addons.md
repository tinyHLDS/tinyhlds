# Add-ons

Everything that you add to the game is in one folder, `cstrike/addons/th`:

    addons/th/
      scripting/      one folder for each plugin
      configs/        the settings files
      lang/           texts of your own, for each language
      data/           what the plugins keep, such as statistics
      logs/           one file a day, and errors.log

The server makes the folder on its first start and writes each settings file with a comment
for every setting. An update never changes a settings file that is there.

| File in `configs` | What it sets |
|---|---|
| `admins.toml` | [Who is an admin](admins.md) |
| `plugins.toml` | Which plugins run, on which maps, and which may use the network |
| `plugins/<plugin>.toml` | [The settings of one plugin](plugins.md) |
| `maps/<map>.toml` | Settings for one map; `maps/prefix_zm.toml` for all maps that start with `zm_` |
| `cvars.toml` | Server settings, applied after `server.cfg` |
| `commands.toml` | Another right for a command |
| `databases.toml` | Databases that plugins may use |
| `voice.toml` | [Voice between old and new clients](voice.md) |
| `steam.toml` | [The connection to Steam](steam.md) |
| `identity.toml` | [Who may join, and under which id](identity.md) |
| `filecheck.toml` | [Checking players' files](filecheck.md) |
| `resources.toml` | [Where custom models, sounds and maps are](#custom-models-sounds-and-maps) |
| `web.toml` | [Web pages of plugins](../mods/web.md) |
| `th.toml` | Language, logs and other settings of the add-ons themselves |

## Add a plugin

Copy its folder to `scripting/` and type `th load <name>` in the server console, or restart
the server.

## Custom models, sounds and maps

Put them in a folder beside the game folder: `cstrike_custom` for `cstrike`, `valve_custom` for
`valve`. Inside, use the same folders as in the game:

    cstrike/
    cstrike_custom/
      models/medkit.mdl
      sound/misc/talk.wav
      maps/my_map.bsp

The server looks there first, then in the game folder. Plugins name a file as usual:
`models/medkit.mdl`. Players download what they miss.

- Give a changed file a new name. A player who has a file with the same name keeps the old one.
- With `sv_downloadurl`, put the files on your web server too.
- `server.cfg` and `addons` stay in the game folder.

`configs/resources.toml` sets the folders, the first one first. Restart the server after a change.

```toml
folders = ["{game}_custom", "shared_files"]   # [] for none
```

## Control the plugins

In the server console or over rcon:

| Command | What it does |
|---|---|
| `th plugins` | The plugins, their state and the time they used. |
| `th reload <name>` | Load a changed plugin. The old one stays when the new one fails. |
| `th reload configs` | Read the settings files again, without a map change. |
| `th pause <name>`, `th unpause <name>` | Stop and continue a plugin. |
| `th load <name>`, `th unload <name>` | Add and remove a plugin. |

To switch a plugin off for good, write this in `configs/plugins.toml`:

```toml
[imessage]
enabled = false
```
