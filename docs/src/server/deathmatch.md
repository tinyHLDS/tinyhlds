# Deathmatch

The dead come back, with gun menus, preset spawn places, spawn protection, free-for-all,
tickets and an item mode. Set `enabled = true` in `configs/plugins/deathmatch.toml`.

Everything else is set in `configs/plugins/deathmatch/`:

| File | What |
| --- | --- |
| `settings.toml` | The settings, section by section, with their explanations. `[ffa]`, `[ticketing]` and `[items]` are off at first. |
| `spawns-<map>.toml` | `points`: spawn places, `[x, y, z, pitch, yaw, roll, team, vpitch, vyaw, vroll]`. |
| `items-<map>.toml` | `items`: the item mode's items, `[name, x, y, z, yaw]`, the yaw optional. |

`csdm_menu` opens the menu (right `menu`). The editors are `edit_spawns` and `edit_items`
(right `map`), and there are `csdm_enable`, `csdm_disable` and `csdm_reload`. What a menu
changes or an editor saves is kept in the plugin's store, under `data`, and is read before
the files. An edited file is read at the next map.

While it runs, `mp_forcerespawn` and `mp_respawn_immunitytime` are 0, and with
free-for-all `mp_friendlyfire`, `mp_freeforall` and `bot_deathmatch` are 1. They get your
values back when the plugin stops.

The plugin is a Lua version of CSDM by David "BAILOPAN" Anderson, KWo and their contributors, under
the GNU GPL ([License](../contributing/licensing.md)).

Work at a spawn is done one player every other frame, so that the server does not pause
the plugin over its frame budget. Some quirks: `drop_time` in `[items]` sets the item
respawn time, "Add glock18" in the item editor places a p228, and `show_state` in
`[ticketing]` changes nothing (the plugin reads `show_status`). Rounds still end when a
whole team is dead at once.
