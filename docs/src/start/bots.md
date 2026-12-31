# Bots

The bots are the ones many know from Counter-Strike 1.6's successors: they buy, plant,
defuse, rescue hostages and use the radio. The release has the three files they need in
`cstrike`: `game.cfg`, `game_init.cfg` (with `bot_enable 1`) and `BotProfile.db`.

None join until you ask for some, for example with `bot_quota 10`. They then wait until a
human has picked a team. `bot_join_after_player 0` lets them play alone.

| Command | What it does |
|---|---|
| `bot_add`, `bot_add_t`, `bot_add_ct` | Add one bot. |
| `bot_quota 10` | Keep this many bots on the server. |
| `bot_difficulty 2` | 0 easy, 1 normal, 2 hard, 3 expert, for bots that join from now on. |
| `bot_join_after_player 0` | Do not wait for a human. |
| `bot_auto_vacate 1` | Keep one place free for a human. |
| `bot_kick` | Remove all bots. |

To keep the settings, put them in `server.cfg` together with the line
`mapchangecfgfile server.cfg`. Without that line, a map change sets some of them back, as
[Your own settings](install.md#5-your-own-settings) explains.

The bots learn a map the first time they play on it. The server writes what they learned to
`maps/<map>.nav`. That takes up to a minute or so, and the game stands still for short
moments meanwhile. From then on the bots are ready at once on that map.

`BotProfile.db` holds the names and the skill of the bots. It is a text file: change it, or
use the file of another server.
