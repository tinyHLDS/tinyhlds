# Voice between old and new clients

Old clients speak and hear one voice format (Speex). New Steam clients speak and hear
another (Opus). Without help they cannot hear each other. The server can convert.

This is part of the server itself, not a script plugin. It is off until you turn it on in
`addons/th/configs/voice.toml`. The server
writes this file on its first start, and reads it at its start and on a map change.

| Setting | Default | Meaning |
|---|---|---|
| `enabled` | false | Convert voice. |
| `default_codec` | `speex` | What a client gets before it has said which game version it has: `speex` or `opus`. |
| `hltv_codec` | `opus` | What an HLTV proxy gets: `speex` or `opus`. |

Example:

```toml
enabled = true
default_codec = "speex"
hltv_codec = "speex"
```

With it on, the server asks each client for its game version when it joins. A client newer
than build 4554 gets the new format. Who hears whom stays as it was. A packet that is too
big, or comes too fast, reaches nobody. Conversion runs apart from the game, so it does not
slow it down; it costs some processor time while old and new clients talk to each other.
