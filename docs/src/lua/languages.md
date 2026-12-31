<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Languages

Texts in the language of each player. Guide: [Players, texts, menus and languages](../mods/players.md).

## t

```lua
hl.t(player: integer, key: string, ...: any) -> string
```

The phrase in the player's language. {1}, {2} take the further arguments, {name} the keys of one table. A missing phrase is the key.

## say_t

```lua
hl.say_t(player: integer, key: string, ...: any)
```

A chat line from a phrase, each in the receiver's language. 0 is everybody.

## center_t

```lua
hl.center_t(player: integer, key: string, ...: any)
```

As say_t, in the middle of the screen.

## language

```lua
hl.language(player: integer) -> string
```

The player's language: setinfo lang when there are texts for it, else th.toml's language, else en. 0 is the server.

## languages

```lua
hl.languages() -> string[]
```

The codes there are texts for.

## has_language

```lua
hl.has_language(code: string) -> boolean
```

Whether there are texts in this language.

## has_phrase

```lua
hl.has_phrase(key: string, code: string?) -> boolean
```

Whether a phrase exists, in en when no code is given.

## add_phrases

```lua
hl.add_phrases(code: string, texts: table)
```

Add phrases from the script, over those of the files.
