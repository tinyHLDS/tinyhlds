# The Lua API

Everything a script can do is in the table `hl`. New here? Start with
[Set up and write your first script](../mods/setup.md). To find a name, press
<kbd>S</kbd> and type it.

## How to read these pages

```lua
hl.name(first: integer, second: string?) -> number
```

- `first: integer` is an argument and its type. `integer` is a whole number,
  `number` any number, `string` a text, `boolean` is `true` or `false`.
- A `?` behind a type means that it may be left out or `nil`.
- `-> number` is what the call gives back.
- A place, speed or direction is three numbers, one after the other:
  `local x, y, z = hl.origin(ent)`.
- A player, a weapon and every other object is a number. Players are 1 to
  `hl.max_clients()`. Number 0 is the map itself. A number is used again after
  its object is gone, so keep an object with [`hl.ref`](objects.md#ref).
- A call with a wrong argument stops your handler with an error in the log, and
  the game goes on. See [Errors and speed](../mods/performance.md).

Your editor can show all of this while you type:
[Help from your editor](../mods/setup.md#help-from-your-editor).
