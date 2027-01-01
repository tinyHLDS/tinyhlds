# Plugins in addons/th

A server makes `<game>/addons/th` on its first start. A folder in
`addons/th/scripting/` is a plugin and runs, with no option on the command line:

    addons/th/
      scripting/zombie/zombie.lua    the file that starts; lib/ holds more files
      configs/th.toml                the size and the age of the logs
      configs/plugins.toml           which plugins run, on which maps
      configs/cvars.toml             server settings, applied after server.cfg
      configs/resources.toml         where custom models, sounds and maps are
      configs/plugins/zombie.toml    the plugin's settings, written on its first run
      configs/maps/de_dust2.toml     for one map: [zombie] settings and [cvars]
      configs/maps/prefix_zm.toml    the same for all maps that start with zm_
      logs/                          one file a day, and errors.log
      data/

The file that starts has the folder's name, or is the only `.lua` file, or is named
by `main` in `plugins.toml`. A new release never changes a file that is there.

```toml
[zombie]
enabled = true
maps = ["zm_*"]
main = "zombie_plague.lua"
```

A plugin says what it is and what it needs with `hl.plugin`, declares its settings
with `hl.config`, and loads its own files with `require`, which reads nothing
outside the plugin's folder:

<!-- example: declare | expect: 3 rounds -->
```lua
hl.plugin{ name = "Rounds", version = "1.0", author = "me" }

local settings = hl.config{
  rounds = { default = 3, min = 1, max = 10, help = "Rounds of one game." },
}

hl.on_map_start(function()
  hl.log(settings.rounds .. " rounds")
end)
```

The map's file wins over the prefix's file, which wins over the plugin's file, which
wins over the default. A value that is not allowed is logged with its file and line,
and the default is used. A broken file keeps its last good values.

The life of a plugin, in order: the file runs, `hl.on_precache` (the only place for
`hl.precache_model` and its kin), then at each map start `hl.on_configs_loaded` and
`hl.on_map_start`, then `hl.on_map_end`. `hl.on_config_changed`, `hl.on_plugin_pause`,
`hl.on_plugin_unpause` and `hl.on_plugin_end` tell of the rest, and
`hl.set_fail_state` stops a plugin that cannot work. These events, `require` and the
folder functions work only for a plugin in `addons/th`.

In the server console or over rcon:

    th plugins                 the plugins, their state and the time they used
    th reload <name|all>       a changed plugin; the old one stays when the new one fails
    th reload configs          the config files, without a map change
    th pause|unpause <name>
    th load|unload <name>
