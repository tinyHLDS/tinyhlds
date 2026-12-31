<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Files and JSON

Guide: [Files and JSON](../mods/data.md#files-and-json).

## file

```lua
hl.file
```

Files in addons/th/data/&lt;plugin>; configs: and scripting: paths read those folders. read, write, append, delete, rename, list, exists, size, time, mkdir, rmdir take a callback as the last argument while the game runs; open gives a handle at load time; pack and unpack make little endian numbers.

## json

```lua
hl.json
```

JSON: decode(text) gives the value, or nil and where the text is wrong; encode(value, pretty) gives the text, or nil and where the value is wrong; valid(text); equals(a, b); array(t) marks a table as a list, so an empty one is written [] and not {}; null stands for a JSON null.

## read_toml

```lua
hl.read_toml(name: string) -> table?
```

The table of configs/plugins/&lt;plugin>/name.toml, or nil. Only for a plugin in addons/th.

## hl.file.read

```lua
hl.file.read(path: string, done: function?) -> string?
```

The bytes of a file.

## hl.file.write

```lua
hl.file.write(path: string, data: string, done: function?) -> boolean?
```

Writes a file anew; the old one stays until the new one is whole.

## hl.file.append

```lua
hl.file.append(path: string, data: string, done: function?) -> boolean?
```

Adds to the end of a file.

## hl.file.delete

```lua
hl.file.delete(path: string, done: function?) -> boolean?
```

Removes a file.

## hl.file.rename

```lua
hl.file.rename(from: string, to: string, done: function?) -> boolean?
```

Renames a file.

## hl.file.list

```lua
hl.file.list(path: string?, done: function?) -> string[]?
```

The names in a folder; a folder ends with /.

## hl.file.exists

```lua
hl.file.exists(path: string, done: function?) -> string|false
```

"file", "folder" or false.

## hl.file.size

```lua
hl.file.size(path: string, done: function?) -> integer?
```

The bytes a file has.

## hl.file.time

```lua
hl.file.time(path: string, done: function?) -> integer?
```

When a file was last written, in seconds since 1970.

## hl.file.mkdir

```lua
hl.file.mkdir(path: string, done: function?) -> boolean?
```

Makes a folder.

## hl.file.rmdir

```lua
hl.file.rmdir(path: string, done: function?) -> boolean?
```

Removes an empty folder.

## hl.file.open

```lua
hl.file.open(path: string, mode: string?) -> hl.File?
```

A handle: r, w, a, r+ or w+. Only while the map loads.

## hl.file.pack

```lua
hl.file.pack(kind: string, ...: number) -> string
```

Numbers (i8, u8, i16, u16, i32, u32, f32) as little endian bytes.

## hl.file.unpack

```lua
hl.file.unpack(kind: string, bytes: string, place: integer?, count: integer?) -> number|number[]
```

The numbers in the bytes.

## File:read

```lua
File:read(bytes: integer?) -> string?
```

The next bytes.

## File:line

```lua
File:line() -> string?
```

The next line.

## File:lines

```lua
File:lines() -> function
```

For a for loop over the lines.

## File:write

```lua
File:write(...: string) -> boolean?
```

Writes the texts.

## File:seek

```lua
File:seek(whence: string?, offset: integer?) -> integer?
```

Moves from set, cur or end and gives the place.

## File:tell

```lua
File:tell() -> integer?
```

The place.

## File:eof

```lua
File:eof() -> boolean
```

Whether the end is reached.

## File:flush

```lua
File:flush() -> boolean?
```

Writes what is held back.

## File:close

```lua
File:close() -> boolean?
```

Ends the handle.

## File:read_num

```lua
File:read_num(kind: string, count: integer?) -> number|number[]?
```

Reads binary numbers.

## File:write_num

```lua
File:write_num(kind: string, ...: number) -> boolean?
```

Writes binary numbers.

## hl.json.decode

```lua
hl.json.decode(text: string) -> any
```

The value of a JSON text, or nil and where it is wrong.

## hl.json.encode

```lua
hl.json.encode(value: any, pretty: boolean?) -> string?
```

The text of a value, or nil and where it is wrong.

## hl.json.valid

```lua
hl.json.valid(text: string) -> boolean
```

Whether the text is JSON.

## hl.json.equals

```lua
hl.json.equals(a: any, b: any) -> boolean
```

Whether two values give the same text.

## hl.json.array

```lua
hl.json.array(list: table?) -> table
```

Marks a table as a list, so an empty one is written [].
