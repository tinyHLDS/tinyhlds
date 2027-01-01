<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Setting up events

How a script sets up events, answers them, and follows its own life. The events themselves are in the four event lists. Guide: [Events](../mods/events.md).

## BLOCK

```lua
hl.BLOCK
```

Return it from a before handler to stop the game's own step. When the step has an answer, return that after it, as in return [`hl.BLOCK`](events.md#block), false.

## OVERRIDE

```lua
hl.OVERRIDE
```

Return it, with a value, to let the step run but answer with your value.

## set_arg

```lua
hl.set_arg(name_or_index: string|integer, value: any)
```

Change an argument of the step, inside a before handler. A vector takes three numbers.

## on_class

```lua
hl.on_class(class: string, event: string, opts: table?, handler: fun(...)) -> table
```

Run handler for one event of the objects of one class only, such as [`hl.on_class`](events.md#on_class)('weapon_ak47', 'primary_attack', fn). The handler takes the arguments of the event's `hl.on_`&lt;hook> and can block, replace and change them as there; opts {post=true} runs it after, with the answer last. The handle has stop() and start(). Events: see the guide. Only while the script loads.

## on_player_event

```lua
hl.on_player_event(event: string, opts: table?, handler: fun(...)) -> table
```

[`hl.on_class`](events.md#on_class) for every player, bots too. Only while the script loads.

## on_object

```lua
hl.on_object(ent: integer, handlers: table?)
```

The functions touch(ent, other), think(ent), blocked(ent, other) and use(ent, activator, caller, use_type, value) of one object; [`hl.BLOCK`](events.md#block) stops the game's own. nil ends them; they end with the object.

## on_command

```lua
hl.on_command(name: string, handler: fun(player: integer, args: string): boolean?)
```

A client sends the command `name`. Return true when you handled it. Only while the script loads.

## on_menu_select

```lua
hl.on_menu_select(handler: fun(player: integer, key: integer))
```

A player picks a slot of a menu this script showed with show_menu. Only while the script loads.

## on_message

```lua
hl.on_message(name_or_id: string|integer, opts: table|function, handler: fun(msg: table)?) -> table
```

Listen to a message to players. Options: player, alive, dead, bots, once, where={[position]=value or function}, after, block. msg has name, id, dest, player, entity, origin and args(), get(i), set(i, value), type(i), count(), stop(). Returns a handle with stop() and start().

## on_log

```lua
hl.on_log(opts: table|function, handler: fun(line: table)?) -> table
```

Listen to the game log. Options: match, count, where={[position]=value or function}, once, block. line has text, args, quoted, players and stop(). Returns a handle with stop() and start().

## on_map_start

```lua
hl.on_map_start(handler: fun())
```

A map starts. Only while the script loads.

## on_map_end

```lua
hl.on_map_end(handler: fun())
```

The map is left. Only while the script loads. Only for a plugin in addons/th.

## on_precache

```lua
hl.on_precache(handler: fun())
```

The map loads: precache here. Only while the script loads. Only for a plugin in addons/th.

## on_configs_loaded

```lua
hl.on_configs_loaded(handler: fun())
```

The server settings of the map are in place. It comes before on_map_start. Only while the script loads. Only for a plugin in addons/th.

## on_config_changed

```lua
hl.on_config_changed(handler: fun(key: string, new: any, old: any))
```

A setting of [`hl.config`](plugins.md#config) has a new value. Only while the script loads. Only for a plugin in addons/th.

## on_plugin_pause

```lua
hl.on_plugin_pause(handler: fun())
```

The plugin is about to pause. Only while the script loads. Only for a plugin in addons/th.

## on_plugin_unpause

```lua
hl.on_plugin_unpause(handler: fun())
```

The plugin runs again. Only while the script loads. Only for a plugin in addons/th.

## on_plugin_end

```lua
hl.on_plugin_end(handler: fun())
```

The plugin is unloaded or reloaded, or the server stops. Only while the script loads. Only for a plugin in addons/th.

## call_class

```lua
hl.call_class(ent: integer, event: string, other: integer, hooks: boolean)
```

Runs an event or question of an entity, with or without plugin hooks.

| Argument | Type | Meaning |
| --- | --- | --- |
| `ent` | integer | Entity number of the entity. Players use their slot number. |
| `event` | string | Name of the event to run, such as think or touch. |
| `other` | integer | Entity number of the other entity. |
| `hooks` | boolean | Whether plugin hooks run for the event. |
