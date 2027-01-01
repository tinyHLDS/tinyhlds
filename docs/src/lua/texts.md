<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Chat, texts and menus

Everything a player can read or pick. Example: [A vote](../mods/recipes.md#a-vote). Guide: [Players, texts, menus and languages](../mods/players.md).

## say

```lua
hl.say(player: integer, text: string)
```

Chat text to one player.

## chat

```lua
hl.chat(player: integer, text: string)
```

Sends a chat line to one player. Lines over 187 bytes are cut.

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. |
| `text` | string | The text. |

## chat_all

```lua
hl.chat_all(text: string)
```

Sends a chat line to all players.

| Argument | Type | Meaning |
| --- | --- | --- |
| `text` | string | The text. |

## chat_team

```lua
hl.chat_team(team: string, text: string)
```

Sends a chat line to a team.

| Argument | Type | Meaning |
| --- | --- | --- |
| `team` | string | Team name: ct or t. |
| `text` | string | The text. |

## chat_color

```lua
hl.chat_color(player: integer, text: string, color: string?)
```

A chat line with color bytes; color 'red', 'blue' or 'grey' is what [`hl.TEAM`](texts.md#team) shows. 0 is everybody.

## DEFAULT

```lua
hl.DEFAULT()
```

The byte that makes chat text normal.

## TEAM

```lua
hl.TEAM()
```

The byte that gives chat text a team's color.

## GREEN

```lua
hl.GREEN()
```

The byte that makes chat text green.

## center_print

```lua
hl.center_print(player: integer, text: string)
```

Shows text in the middle of a player's screen.

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. |
| `text` | string | The text. |

## hud

```lua
hl.hud(player: integer, text: string, options: table?)
```

Text on the screen: x, y (0 to 1, -1 centres), color, color2, effect, fxtime, hold, fadein, fadeout, channel 1 to 4 or slot (a name plugins share), big=true for director text. 0 is everybody.

## clear_hud

```lua
hl.clear_hud(player: integer, slot: string|integer)
```

Remove the text of a slot or channel.

## hud_text

```lua
hl.hud_text(player: integer, channel: integer, x: number, y: number, color_x: number, color_y: number, color_z: number, hold: number, text: string)
```

Shows colored text on a player's screen at a chosen place.

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. |
| `channel` | integer | Text channel 1 to 4. A new text replaces the old one on the same channel. |
| `x` | number | Position from left 0 to right 1, or -1 for the center. |
| `y` | number | Position from top 0 to bottom 1, or -1 for the center. |
| `color_x`, `color_y`, `color_z` | number | Red, green and blue, each 0 to 255. |
| `hold` | number | Time in seconds it stays fully shown. |
| `text` | string | The text. |

## motd

```lua
hl.motd(player: integer, text: string, title: string?)
```

The window of the message of the day, with up to 1536 bytes.

## menu

```lua
hl.menu(spec: table) -> table
```

A menu: title, items ({text= (a string, or a function(player, item) asked only when its page is shown), right=, enabled=, hide=, on_select=, ...} or {blank=true} or {label=}), on_select(player, item, index, menu), on_close(player, reason, menu), exit, page_size, hide. It has show(player, seconds?, page?), close(player) and add(item). Reasons: exit, replaced, dead, left, timeout, closed, map, gone.

## menu_open

```lua
hl.menu_open(player: integer) -> table?, integer?
```

The menu of this plugin the player has open, and its page.

## player_menu

```lua
hl.player_menu(spec: table) -> table
```

A menu of players: title, players (a filter of [`hl.players`](players.md#players)), on_select(player, target, menu), on_close.

## show_menu

```lua
hl.show_menu(player: integer, keys: integer, seconds: integer, text: string)
```

Shows a text menu to a player.

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | Player number (slot), from 1. |
| `keys` | integer | One bit for each number key the menu accepts: 1 for key 1, 2 for key 2, 4 for key 3. Key 0 is 512. |
| `seconds` | integer | Seconds the menu stays, -1 for no limit. |
| `text` | string | The lines of the menu. \n starts a new line; \r, \y, \w and \d color what follows. |

## death_message

```lua
hl.death_message(killer: integer, victim: integer, headshot: boolean?, weapon: string?)
```

A line in the kill list of everybody.
