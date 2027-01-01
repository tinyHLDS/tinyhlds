<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Places and connections

Where a player is, web requests and sockets. Example: [Ask a web server](../mods/recipes.md#ask-a-web-server). Guide: [Connections](../mods/network.md#connections).

## geo

```lua
hl.geo(who: integer|string, language: string?) -> table?
```

Where a player or address is, from a .mmdb file in addons/th/data: code, code3, country, continent_code, continent, region_code, region, city, time_zone, latitude, longitude. Names in the player's language where the file has it. nil without a file or an entry.

## geo_distance

```lua
hl.geo_distance(a: table|integer|string, b: table|integer|string) -> number?
```

Kilometres between two places (players, addresses or results of [`hl.geo`](internet.md#geo)).

## http

```lua
hl.http
```

Web requests that do not hold up the game. done(response, err) gets a table with status, headers and body. The plugin's network setting must allow the host.

## socket

```lua
hl.socket(spec: {type: string?, host: string, port: integer, timeout: number?, on_connect: fun(s: hl.Socket)?, on_data: fun(s: hl.Socket, bytes: string)?, on_close: fun(s: hl.Socket, err: string?)?}) -> hl.Socket?, string?
```

A tcp or udp connection, without waiting. Off unless the owner sets network for the plugin in plugins.toml.

## hl.http.get

```lua
hl.http.get(url: string, options: table?, done: fun(response: table?, err: string?)) -> boolean?, string?
```

Fetches a page. Options: headers, timeout.

## hl.http.head

```lua
hl.http.head(url: string, options: table?, done: fun(response: table?, err: string?)) -> boolean?, string?
```

Fetches only the status and the headers.

## hl.http.delete

```lua
hl.http.delete(url: string, options: table?, done: fun(response: table?, err: string?)) -> boolean?, string?
```

Sends a DELETE.

## hl.http.post

```lua
hl.http.post(url: string, body: string, options: table?, done: fun(response: table?, err: string?)) -> boolean?, string?
```

Sends a body. Options: headers, timeout.

## hl.http.put

```lua
hl.http.put(url: string, body: string, options: table?, done: fun(response: table?, err: string?)) -> boolean?, string?
```

Sends a body with PUT.

## hl.http.patch

```lua
hl.http.patch(url: string, body: string, options: table?, done: fun(response: table?, err: string?)) -> boolean?, string?
```

Sends a body with PATCH.

## Socket:send

```lua
Socket:send(bytes: string) -> boolean?, string?
```

Queue bytes to send.

## Socket:close

```lua
Socket:close() -> nil
```

Close after what was queued is sent. No callback runs after it.
