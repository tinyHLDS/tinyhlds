# Who a player is

`addons/th/configs/identity.toml` says which clients may join and which id each one gets.
Admins, bans and statistics go by that id. It is off until you write `enabled = true`, and
the server reads it at its start and at each map start.

```toml
enabled = true
salt = "a long secret text of your own"

[ids]
steam = "own"
revemu = "own"
no-steam-48 = "by-address"   # refused unless you say otherwise
```

## The salt

**Set the salt once and never change it.** With another salt, every player without real Steam
gets a new id, and loses the bans, statistics and admin rights of the old one.

- Write 16 characters or more; the first 63 count. `openssl rand -hex 16` makes a good one.
- Keep it secret, and keep a copy with your backups.
- Use the same salt on all servers that share bans or statistics.
- Moving from another server add-on of this kind? Use its salt, and your players keep their ids.

Ids of clients without real Steam are made from what the client sends and the salt. Without a
salt, such clients are refused where their rule is `"own"`.

## Confirmed ids

Only an id that Steam approved is confirmed. That needs the connection
to Steam ([its page](steam.md)): without it even real Steam players count as `no-steam-47` or
`no-steam-48`, which are refused by default. Any other id is only as true as what the
client says, so somebody who learns it can play under it. For that reason an entry of
`admins.toml` with a `steam_id` counts for confirmed players only. Give other admins a
name with a password, or set `admin_by_unconfirmed_id = true` and accept the risk.

## Kinds and ids

The `[ids]` table has one line for each kind: `steam`, `steam-pending`
(a client whose number cannot be used), `hltv`, `no-steam-47`, `no-steam-48`, `revemu`,
`revemu-2013`, `steamclient-2009`, `old-revemu`, `steam-emu`, `avsmp`, `sxe` and `setti`.
The file that comes with the server lists the words each line takes. `clients_per_id`
says how many players may have one id at a time (1). `hltv_from` is the one address that
HLTV may join from while `hltv` is refused. `sxe_ids`, off, lets a sXe Injected client
name its own id. `id_scheme = "previous"` is for ids made with the older scheme.

Protocol 47 clients can join while identity is on.

## Queries

The `[queries]` table answers server lists. `answer` is `"source"`,
`"goldsource"` (for old lists and favourites) or `"hybrid"` (both; `fix_server_browser`
helps the old server browser with it). With identity on, a player or rules query needs
the number the server gave that address first. `flood_limit` limits the queries of each
address: more than `flood_ban_rate` a second and it gets no answer for
`flood_ban_minutes`. The ban touches queries and new connects only, never a player who is
already in, because an address in a query can be forged. `exceptions` lists addresses
that are never limited.

## Scripts

`hl.identity(player)` gives `kind`, `protocol` and `confirmed`:

```lua
local who = hl.identity(player)
if who and not who.confirmed then
  hl.say(player, "Steam did not confirm your id.")
end
```
