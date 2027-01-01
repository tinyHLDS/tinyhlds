<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Your own bots

A bot of your own does nothing by itself: your script moves it in each [`on_start_frame`](on-game.md#on_start_frame). Example: [A bot of your own](../mods/recipes.md#a-bot-of-your-own).

## create_bot

```lua
hl.create_bot(name: string, team: string) -> integer
```

Adds a player that your script controls. Take it away with hl.kick.

| Argument | Type | Meaning |
| --- | --- | --- |
| `name` | string | Name of the player. |
| `team` | string | ct or t. |

**Returns** the player number of the bot.

## move_bot

```lua
hl.move_bot(player: integer, pitch: number, yaw: number, forward: number, side: number, up: number, buttons: integer)
```

Moves a player of create_bot for this frame. Call it once in each frame.

| Argument | Type | Meaning |
| --- | --- | --- |
| `player` | integer | A player of create_bot. |
| `pitch` | number | Where it looks, in degrees: -89 is up, 89 is down. |
| `yaw` | number | Where it looks, in degrees around. |
| `forward` | number | Speed forward, 250 to run. Less than 0 goes back. |
| `side` | number | Speed to the right. |
| `up` | number | Speed up, in water. |
| `buttons` | integer | The keys it holds, from hl.BUTTON. |

## path

```lua
hl.path(from: integer|number[], to: integer|number[]) -> table?, boolean|string
```

A way to walk, from the map's navigation file: a list of points {x, y, z}, each with ladder ('up' or 'down'), crouch and jump where needed. The second value is false when it ends short of the goal. nil and the reason when there is none.
