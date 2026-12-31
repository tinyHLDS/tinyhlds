<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# What a player sees and presses

Change what one player is told, and the player's input. Guides: [What one player is told](../mods/world.md#what-one-player-is-told) and [The command of a player](../mods/world.md#the-command-of-a-player).

## on_add_to_full_pack

```lua
hl.on_add_to_full_pack(filter: table?, handler: fun(player: integer, ent: integer, state: table))
```

What one player is about to be told about one object. Read and write the fields of state (origin, angles, modelindex, sequence, frame, skin, effects, scale, rendermode, renderamt, rendercolor, renderfx, solid and more); state.shown = false or returning [`hl.BLOCK`](events.md#block) hides it from this player, true shows one that the game left out. Only this player's copy changes. filter = {player=, ent=, class=} is checked before the handler runs; use it. Only while the script loads.

## on_client_data

```lua
hl.on_client_data(filter: table?, handler: fun(player: integer, data: table))
```

What a player is about to be told about itself: health, maxspeed, fov, view_ofs, punchangle, weapons, viewmodel and more. filter = {player=}. Only while the script loads.

## on_create_baseline

```lua
hl.on_create_baseline(filter: table?, handler: fun(ent: integer, state: table))
```

The baseline of an object, made as the map starts. filter = {ent=, class=}. Only while the script loads.

## set_view

```lua
hl.set_view(player: integer, view: string?)
```

The view of a player: 'third_person', 'upleft', 'top', or 'none' for their own eyes. A camera object follows the player.

## attach_view

```lua
hl.attach_view(player: integer, ent: integer?)
```

The player looks from ent; without it from their own eyes again.

## crosshair

```lua
hl.crosshair(player: integer, pitch: number, yaw: number)
```

Moves a player's crosshair by these degrees, -25 to 25.

## cmd

```lua
hl.cmd(player: integer) -> table?
```

The command whose on_cmd_start runs: buttons, impulse, forwardmove, sidemove, upmove, msec, viewangles. nil at any other time.

## set_cmd

```lua
hl.set_cmd(player: integer, field: string, ...: number)
```

In on_cmd_start, changes a field of the command before the move runs on it; viewangles takes three numbers. msec cannot change.
