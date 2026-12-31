# Admins

Write them in `addons/th/configs/admins.toml`:

```toml
[[admin]]
player_name = "owner"
password = "a long password"     # or "sha256:<hex>"
can = ["all"]
```

The player types `setinfo _pw "a long password"` before joining. An `ip = "..."` entry
needs no password.

**A SteamID alone gives no rights on this server as it ships.** Without
[the connection to Steam](steam.md) nobody checks SteamIDs, so anybody could claim one. Turn
that connection on, and an entry with `steam_id` counts once Steam has approved the player.
Until then use a name with a password, or an address.

The rights these plugins ask for are `kick`, `ban`, `ban_forever`, `slay`, `map`, `cvar`,
`cvar_protected`, `rcon`, `chat`, `vote`, `menu`, `team`, `admin`, `slots`, `join`,
`immunity` and `config`. `all` is every right but `ignore_immunity`. A player with
`immunity` cannot be the target of an admin without `ignore_immunity`.

Groups of rights, tags and rights for everyone are in
[Commands, rights and settings](../mods/commands.md).
