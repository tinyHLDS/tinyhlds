<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Places and connections

Where a player is, web requests and sockets. Guide: [Connections](../mods/network.md#connections).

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

Requests under the same network rule: get(url, options, done) and post(url, body, options, done); done(response, err) gets status, headers and body.

## socket

```lua
hl.socket(spec: {type: string?, host: string, port: integer, timeout: number?, on_connect: fun(s: hl.Socket)?, on_data: fun(s: hl.Socket, bytes: string)?, on_close: fun(s: hl.Socket, err: string?)?}) -> hl.Socket?, string?
```

A tcp or udp connection, without waiting. Off unless the owner sets network for the plugin in plugins.toml.

## hl.http.get

```lua
hl.http.get(url: string, options: table?, done: fun(response: table?, err: string?)) -> boolean?, string?
```

GET a page. options: headers, timeout.

## hl.http.post

```lua
hl.http.post(url: string, body: string, options: table?, done: fun(response: table?, err: string?)) -> boolean?, string?
```

POST a body. options: headers, timeout.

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
