<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Plugins

What a plugin knows about itself and about the others. Guide: [Plugins in addons/th](../mods/plugin-folder.md).

## plugin

```lua
hl.plugin(info: table)
```

What the plugin is: name, version, author, and needs, the plugins that load first. Only while the script loads.

## config

```lua
hl.config(settings: table) -> table
```

Declares settings, each {default=, type=, min=, max=, choices=, help=}, and returns their values, from the plugin's, the map prefix's and the map's TOML files. Only while the script loads.

## dir

```lua
hl.dir(kind: string) -> string
```

A folder from the game folder: base, configs, data, custom, logs or plugin. Only for a plugin in addons/th.

## plugins

```lua
hl.plugins() -> table[]
```

The plugins of addons/th: name, title, version, author, status (running, paused or failed), provides, error.

## plugin_info

```lua
hl.plugin_info(name: string) -> table?
```

The entry of [`hl.plugins`](plugins.md#plugins)() of one plugin.

## pause_plugin

```lua
hl.pause_plugin(name: string)
```

Pauses a plugin at the next frame. Only for a plugin in addons/th.

## unpause_plugin

```lua
hl.unpause_plugin(name: string)
```

Continues a paused plugin at the next frame. Only for a plugin in addons/th.

## set_fail_state

```lua
hl.set_fail_state(reason: string)
```

Stops this plugin with a reason, which the log and th plugins show.
