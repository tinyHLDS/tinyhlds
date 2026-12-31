# The connection to Steam

With this on, the server logs on to Steam as an anonymous game server. Steam checks each
player's ticket, the player gets a real Steam ID for admins and bans, the server is listed
in the server browser, and it can run VAC secure.

It is part of the server itself, not a script plugin. It is off until you turn it on in
`addons/th/configs/steam.toml`. The server writes this file on its first start, and reads it
at its start and on a map change. It is never used with `sv_lan 1`.

You need Steam's own library: the 64-bit `steamclient.so`, or `steamclient64.dll` on Windows.
steamcmd installs it; it does not come with this server. It works on 64-bit Linux and Windows
(x86_64), not in the static musl builds. Without it the server says so in one line and runs as before.

| Setting | Default | Meaning |
|---|---|---|
| `enabled` | false | Log on to Steam. |
| `library` | empty | Where Steam's library is. Empty: `linux64/` beside the game folder, then `~/.steam/sdk64/`; on Windows beside `tinyhlds.exe`, then the folder of Steam. |
| `secure` | true | Ask for VAC secure mode. |
| `port` | 26900 | The port Steam is told it may use. |
| `list` | true | Be listed by the master servers. |

Example:

```toml
enabled = true
library = "/home/hlds/steamcmd/linux64/steamclient.so"
```

On Windows, put the path in single quotes: `library = 'C:\steamcmd\steamclient64.dll'`.

Three start options of HLDS win over the file: `-insecure` (no VAC secure mode),
`-sport <port>` (instead of `port`) and `-nomaster` (not listed). Without `steam.toml` they
do nothing.

A player joins a moment later than without it, because the server waits for Steam's answer.
The Steam ID counts, and admins are recognised by it, once Steam has approved the player.
