<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Time and timers

Run something later or again, and read the clock. Guide: [Timers](../mods/actions.md#timers). Example: [Count down](../mods/recipes.md#count-down).

## timer

```lua
hl.timer(seconds: number, handler: fun(), again: boolean?) -> integer
```

Call handler after some seconds of game time, or again and again.

## cancel_timer

```lua
hl.cancel_timer(id: integer) -> boolean
```

Stop a timer. False when it had ended.

## every

```lua
hl.every(spec: table) -> table
```

A timer: delay, run(timer), and name, count, player (stops when they leave), until_map_end, before_map_end (runs when this much time is left), after_map_start (runs this long after the start). Without count it repeats.

## find_timer

```lua
hl.find_timer(name: string) -> table?
```

The first running timer of a name.

## change_timer

```lua
hl.change_timer(timer: string|table, delay: number) -> integer
```

Give timers a new delay.

## stop_timer

```lua
hl.stop_timer(timer: string|table) -> integer
```

Stop timers by name or handle; how many there were.

## time

```lua
hl.time() -> number
```

Game time in seconds.

## real_time

```lua
hl.real_time() -> number
```

Seconds since the server started.

## host_frame_time

```lua
hl.host_frame_time() -> number
```

Seconds the last frame took.

## time_left

```lua
hl.time_left() -> number?
```

Seconds until mp_timelimit ends the map; nil without a limit.

## time_length

```lua
hl.time_length(seconds: number, player: integer?) -> string
```

A length of time in words.

## clock

```lua
hl.clock() -> integer
```

The wall clock in seconds since 1970.

## date

```lua
hl.date(format: string?, time: integer?) -> string
```

A time as text in the server's time zone, with the % parts of strftime.

## mktime

```lua
hl.mktime(parts: table) -> integer?
```

The seconds of a local time: year, month, day, hour, min, sec.

## parse_time

```lua
hl.parse_time(text: string, format: string?) -> integer?
```

Read a time written with %Y %m %d %H %M %S.

## run

```lua
hl.run(fn: fun(...), ...: any) -> hl.Task
```

Runs fn as a task that can wait. The values after fn are its arguments.

## wait

```lua
hl.wait(seconds: number)
```

Inside [`hl.run`](time.md#run): goes on after some seconds of game time. 0 is the next frame. A change of the map ends the task. A player may have left in the meantime, so check [`hl.valid`](objects.md#valid) or the userid.

## await

```lua
hl.await(start: fun(done: fun(...))) -> any
```

Inside [`hl.run`](time.md#run): calls start(done) and goes on when done is called. Gives what done was given, or nil and why when start returns that. For functions that answer later, such as [`hl.http`](internet.md#http) and databases.

## Task:stop

```lua
Task:stop()
```

Ends the task at its current wait.
