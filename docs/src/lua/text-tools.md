<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Text tools

Patterns, letters of all alphabets, and hashes. Guides: [Patterns](../mods/network.md#patterns) and [Texts of all alphabets, and hashes](../mods/network.md#texts-of-all-alphabets-and-hashes).

## regex

```lua
hl.regex(pattern: string, flags: string?) -> hl.Regex?, string?
```

A compiled pattern of the Rust regex form (no look-around, no back references). flags: i, m, s, x, U. nil and why when the pattern is wrong or too large.

## regex_escape

```lua
hl.regex_escape(text: string) -> string
```

The text with every character that means something in a pattern escaped.

## upper

```lua
hl.upper(text: string) -> string
```

The text in capitals, in every alphabet.

## lower

```lua
hl.lower(text: string) -> string
```

The text in small letters, in every alphabet.

## title

```lua
hl.title(text: string) -> string
```

Each word with a capital first letter and small ones after it.

## utf8_len

```lua
hl.utf8_len(text: string) -> integer
```

How many characters the text has.

## utf8_sub

```lua
hl.utf8_sub(text: string, first: integer, last: integer?) -> string
```

The characters first to last, counted as string.sub counts bytes.

## utf8_cut

```lua
hl.utf8_cut(text: string, bytes: integer) -> string
```

The longest start of the text that is at most bytes long and ends on a whole character.

## is_text

```lua
hl.is_text(text: string, class: string) -> boolean
```

Whether every character is of the class: letter, upper, lower, digit, alnum, space, punct, symbol or control.

## strip_unprintable

```lua
hl.strip_unprintable(text: string) -> string
```

Removes unprintable characters from text.

| Argument | Type | Meaning |
| --- | --- | --- |
| `text` | string | The text. |

**Returns** the text without unprintable characters.

## hash

```lua
hl.hash(kind: string, text: string) -> string
```

The md5, sha1, sha256, crc32, sha3_224 to sha3_512 or keccak_224 to keccak_512 of the text, in hexadecimal. md5 and sha1 are not safe for passwords or signatures.

## hash_file

```lua
hl.hash_file(kind: string, path: string, done: fun(hash: string?, err: string?)?) -> string?, string?
```

The hash of a file, with paths as [`hl.file`](files.md#file) takes them. Without done it works only while the script loads.

## Regex:match

```lua
Regex:match(text: string, start: integer?) -> table?
```

The first match: [0] the whole, [n] and name the groups, from and to its bytes.

## Regex:test

```lua
Regex:test(text: string) -> boolean
```

Whether the text holds a match.

## Regex:all

```lua
Regex:all(text: string, limit: integer?) -> table[]
```

Every match, as match gives them.

## Regex:replace

```lua
Regex:replace(text: string, with: string|fun(m: table): string?, limit: integer?) -> string, integer
```

The text with matches replaced, and how many. In a text $1 and ${name} are the groups; a function gets each match.
