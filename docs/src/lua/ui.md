<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Panels, marks and screens

What a mode shows its players beyond a text or a menu. Everything here ends with the plugin. Guide: [Panels, marks and screens](../mods/ui.md).

## ui

```lua
hl.ui
```

Panels, the game's own HUD, marks in the world and screens with a mouse.

## show_only

```lua
hl.show_only(ent: integer|userdata, who: integer|integer[]|string|function|nil)
```

Who is sent an object: a player, a list of players, a team ('t', 'ct' or 'spectator'), a function that gets a player and answers, or everybody for nil. It is decided at the call; call it again when a team changes. The object still blocks and is hit as before. A player who takes a free place does not see it.

## hl.ui.panel

```lua
hl.ui.panel(spec: table) -> Panel
```

Lines of text on the screen, sent only when they change. In spec: lines, x and y (0 to 1, -1 centres), color, hidden=true, and name (the slot of [`hl.hud`](texts.md#hud)). A line is a text, or a table: name, kind, label, and value for the start. Kinds: 'text'; 'number' (format, as of string.format); 'bar' (max (100), width (20), full ('|'), empty ('.'), show=true adds the number); 'time' (seconds to count down, or up with up=true); 'list' (limit (8)). A player has room for four texts at the same time, those of [`hl.hud`](texts.md#hud) and of other plugins included. Bots get none.

## hl.ui.timer

```lua
hl.ui.timer(player: integer, seconds: number)
```

The round clock counts down from these seconds. 0 is everybody.

## hl.ui.money

```lua
hl.ui.money(player: integer, amount: number, flash: boolean?)
```

The money on the screen, without a change of what the player has.

## hl.ui.score

```lua
hl.ui.score(player: integer, options: table?)
```

The row of a player on the scoreboard: frags, deaths, team ('t', 'ct' or 'spectator'), and the signs dead, bomb and vip. What you leave out is as in the game. to is the one player who sees it.

## hl.ui.team_score

```lua
hl.ui.team_score(team: string, score: integer, to: integer?)
```

The points of 't' or 'ct' on the scoreboard.

## hl.ui.objective

```lua
hl.ui.objective(player: integer, icon: string?, options: table?)
```

The icon beside the round clock, by its name in sprites/hud.txt, such as 'bombticking'. Options: alpha (255) and flash, the seconds between two flashes. Without an icon it goes.

## hl.ui.status

```lua
hl.ui.status(player: integer, text: string)
```

The line at the bottom left, where the game shows whom you aim at.

## hl.ui.hide

```lua
hl.ui.hide(player: integer, parts: string|string[])
```

Hides parts of the HUD until the map ends: 'weapons' (with the ammo), 'flashlight', 'health' (with the armor), 'timer', 'money' and 'crosshair'. Each call names all that is hidden; an empty list shows everything.

## hl.ui.marker

```lua
hl.ui.marker(spec: table) -> Marker
```

A sprite or a model in the world that only some players see. In spec: at ({x, y, z}, or an object to follow), sprite or model, to (as in [`hl.show_only`](ui.md#show_only); a function is asked again all the time), height (45 above an object), scale, alpha (255), frame, color, mode ('additive', 'solid' or 'glow'), through_walls=true, and with that same_size=true, which keeps its size on the screen. Above a dead player it waits. It ends with the object or the map. At most 256 for a plugin; through_walls takes one for each player who sees it.

## hl.ui.screen

```lua
hl.ui.screen(spec: table) -> Screen
```

Models or sprites to choose from with the mouse. In spec: items, title, on_select(player, item, index, screen), on_close(player, reason, screen), seconds (closes by itself), stay=true (a choice does not close it), color (of what the mouse is on), cursor (a sprite), cursor_scale (0.1), and camera = {origin=, angles=}. Without a camera it looks from the player to where there is room. An item: model or sprite, text (shown below when the mouse is on it), x and y (-1 to 1 of the screen; side by side without them), distance (100), width and height (the part that takes the click), angles, sequence, skin, body, scale, stay, on_select(player, item, index, screen), and what you add yourself. The reasons: 'exit' (the second mouse button), 'closed', 'replace', 'dead', 'time' and 'gone'.

## Panel:set

```lua
Panel:set(player: integer, line: string, value: any)
```

Changes a line for one player, or for everybody with 0, which also takes back what was set for single players. false hides the line; nil gives a player the value of everybody again.

## Panel:show

```lua
Panel:show(player: integer?)
```

Shows the panel to one player, or to everybody.

## Panel:hide

```lua
Panel:hide(player: integer?)
```

Hides the panel from one player, or from everybody.

## Panel:color

```lua
Panel:color(player: integer, color: number[]?)
```

Another color for one player, or for everybody with 0.

## Panel:remove

```lua
Panel:remove()
```

Ends the panel.

## Marker:move

```lua
Marker:move(at: number[]|integer|userdata)
```

To another place or object.

## Marker:show_to

```lua
Marker:show_to(who: integer|integer[]|string|function|nil)
```

Other players see it, as in [`hl.show_only`](ui.md#show_only).

## Marker:set

```lua
Marker:set(name: string, value: any)
```

Changes color, scale, alpha, frame or height.

## Marker:is_valid

```lua
Marker:is_valid() -> boolean
```

False once it was removed or what it followed is gone.

## Marker:remove

```lua
Marker:remove()
```

Takes it away.

## Screen:show

```lua
Screen:show(player: integer) -> boolean
```

Opens it for a player, who stands still and cannot shoot until it closes, but can be hurt. False for a bot.

## Screen:close

```lua
Screen:close(player: integer)
```

Closes it for a player.

## Screen:is_open

```lua
Screen:is_open(player: integer) -> boolean
```

Whether the player is at this screen.
