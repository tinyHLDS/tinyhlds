# Patterns, places and connections

## Patterns

`hl.regex(pattern, flags)` compiles a regular expression. It runs in time that grows
in a line with the text, so a pattern cannot hang the server. It has no look-around
and no back references. A pattern is at most 1 KiB, a text 16 KiB, and a search gives
at most 1000 matches.

<!-- addon-example: patterns | expect: patterns: 7 apples, APPLE -->
```lua
local order = assert(hl.regex([[(?<count>\d+) (?<what>\w+)s]], "i"))
local m = order:match("I want 7 apples")
hl.log("patterns: " .. m.count .. " " .. m[2] .. "s, " .. hl.upper(m.what))
```

## Texts of all alphabets, and hashes

`hl.upper`, `hl.lower`, `hl.title`, `hl.is_text(text, class)`, `hl.utf8_len`,
`hl.utf8_sub` and `hl.utf8_cut` count characters, not bytes. Use `hl.utf8_cut` before
a text goes into a field with a limit of bytes, such as a name or a message.
`hl.hash(kind, text)` and `hl.hash_file(kind, path, done)` give md5, sha1, sha256,
crc32, `sha3_224` to `sha3_512` or `keccak_224` to `keccak_512`. md5 and sha1 do not protect passwords.

<!-- addon-example: texts | expect: texts: Ёж ёж 352441c2 -->
```lua
hl.log("texts: " .. hl.title("ЁЖ") .. " " .. hl.utf8_cut("ёжик", 5) .. " "
  .. hl.hash("crc32", "abc"))
```

## Where a player is

Put a `.mmdb` file in the GeoLite2 form, such as `GeoLite2-City.mmdb`, in
`addons/th/data`. The server ships none. It is read as the server starts, or at
`th reload configs` if there was none; another file takes a restart. `hl.geo(player or address,
language)` gives a table or nil, and `hl.geo_distance(a, b)` kilometres.

<!-- addon-example: places | expect: places: nil -->
```lua
local at = hl.geo("127.0.0.1")
hl.log("places: " .. (at and at.country or "nil"))
```

## Connections

A plugin has no network until the owner gives it one in `configs/plugins.toml`:

```toml
[stats]
network = ["stats.example.org"]   # these hosts only

[relay]
network = true                    # any public address

[lab]
network = ["127.0.0.1", "10.0.0.0/8"]
```

An entry is a name, `*.name`, an address or a network. The address that is connected
to is checked, not only the name. A loopback, private or otherwise set-aside address
is allowed only when its address or network is in the list, so a plugin for a database
on the same machine needs both the name and `127.0.0.1`. Every redirect of a request
is checked the same way.

`hl.socket` and `hl.http` return at once; what happens comes to callbacks on a later
frame. A plugin has at most 16 connections, the server 64. A socket holds 256 KiB to
send, and reads no more while the script has not taken what came. An answer of
`hl.http` is at most 1 MiB. Unloading the plugin closes them all.

An `https` address needs a certificate that the machine trusts for that name; any
other is refused, and there is no switch that takes it. For an authority of your own,
add it to the system's certificates, or name a PEM file in `SSL_CERT_FILE` when you
start the server: that file then takes the place of the system's list.

<!-- addon-example: connections | expect: connections: the network is off -->
```lua
local socket, why = hl.socket{
  type = "tcp", host = "stats.example.org", port = 4000,
  on_connect = function(s) s:send("hello\n") end,
  on_data = function(s, bytes) hl.log(bytes); s:close() end,
  on_close = function(s, err) hl.log("closed " .. tostring(err)) end,
}
if not socket then hl.log("connections: " .. why:sub(1, 18)) end
-- hl.http.get("https://stats.example.org/top", function(response, err) end)
```
