<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Sharing between plugins

Functions, events and values that one plugin offers to others. Guide: [Sharing between plugins](../mods/sharing.md).

## provide

```lua
hl.provide(name: string, functions: table<string, function>)
```

Offer a library that other plugins call. Only while the script loads.

## use

```lua
hl.use(name: string, options: {optional: boolean?}?) -> table?, string?
```

The library of another plugin. Its functions take and give plain values: numbers, texts, booleans, tables of them and handles.

## caller

```lua
hl.caller() -> string?
```

In a function of [`hl.provide`](sharing.md#provide) or a listener of [`hl.on_event`](sharing.md#on_event): the plugin that called or fired; nil elsewhere.

## event

```lua
hl.event(name: string, options: {stop: boolean?}?) -> hl.Event
```

An event of the plugins' own, to fire. With stop, a listener may end it.

## on_event

```lua
hl.on_event(name: string, handler: fun(...): any, options: {priority: number?}?)
```

Hear an event of plugins; higher priority first. Return a value to answer, or [`hl.BLOCK`](events.md#block), value to stop it. Only while the script loads.

## shared

```lua
hl.shared
```

Values all plugins see, by name: `hl.shared.name` = value, nil removes. They are copied when set and when read.

## Event:fire

```lua
Event:fire(...: any) -> table[], boolean
```

Call every listener; gives their answers as {plugin=, value=} and whether one stopped the event.
