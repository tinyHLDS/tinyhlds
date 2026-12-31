# tinyhlds

tinyhlds is a dedicated server for Counter-Strike 1.6, written in Rust. Players join it with
the normal game, and it plays like the server you know: same movement, same weapons, same
rounds, same bots. It starts with the same options and reads the same `server.cfg` and maps.

The engine, the game, the bots and the plugin system are one program. Until now you put them
together from several projects: Valve's HLDS or ReHLDS for the engine, ReGameDLL for the game,
Metamod and AMX Mod X for plugins.

## Lighter and smoother

<div class="charts">
<figure>
<figcaption><strong>Memory</strong> 32 test players, shooting. Less is better.</figcaption>
<table style="--max:402"><tbody>
<tr style="--v:402"><th scope="row">Valve HLDS</th><td>402 MB</td></tr>
<tr style="--v:296"><th scope="row">ReHLDS + ReGameDLL</th><td>296 MB</td></tr>
<tr style="--v:300"><th scope="row">ReHLDS + ReGameDLL + AMX Mod X</th><td>300 MB</td></tr>
<tr class="ours" style="--v:84"><th scope="row">tinyhlds, plugins included</th><td>84 MB</td></tr>
</tbody></table>
</figure>
<figure>
<figcaption><strong>Updates each player gets</strong> Per second, with 32 test players at a limit of 100. More is better.</figcaption>
<table style="--max:100"><tbody>
<tr style="--v:71"><th scope="row">Valve HLDS</th><td>71</td></tr>
<tr style="--v:71"><th scope="row">ReHLDS + ReGameDLL</th><td>71</td></tr>
<tr style="--v:68"><th scope="row">ReHLDS + ReGameDLL + AMX Mod X</th><td>68</td></tr>
<tr class="ours" style="--v:93"><th scope="row">tinyhlds, plugins included</th><td>93</td></tr>
</tbody></table>
</figure>
<figure>
<figcaption><strong>Frames the server reaches</strong> Per second, when you ask for 1000, on an empty server. More is better.</figcaption>
<table style="--max:1000"><tbody>
<tr style="--v:733"><th scope="row">Valve HLDS</th><td>733</td></tr>
<tr style="--v:761"><th scope="row">ReHLDS + ReGameDLL</th><td>761</td></tr>
<tr style="--v:755"><th scope="row">ReHLDS + ReGameDLL + AMX Mod X</th><td>755</td></tr>
<tr class="ours" style="--v:1000"><th scope="row">tinyhlds, plugins included</th><td>1000</td></tr>
</tbody></table>
</figure>
<figure>
<figcaption><strong>Processor</strong> 32 test players, shooting, in % of one core. Less is better.</figcaption>
<table style="--max:30.4"><tbody>
<tr style="--v:30.4"><th scope="row">Valve HLDS</th><td>30.4 %</td></tr>
<tr style="--v:21.4"><th scope="row">ReHLDS + ReGameDLL</th><td>21.4 %</td></tr>
<tr style="--v:22.2"><th scope="row">ReHLDS + ReGameDLL + AMX Mod X</th><td>22.2 %</td></tr>
<tr class="ours" style="--v:24.6"><th scope="row">tinyhlds, plugins included</th><td>24.6 %</td></tr>
</tbody></table>
</figure>
</div>

- **A fifth of the memory** of Valve's server, and less than a third of ReHLDS.
- **31% more updates for each player** than ReHLDS, because tinyhlds holds the frame rate you
  ask for. A game that asks for 100 updates a second gets 93 instead of 71.
- **Processor:** less than Valve's server. It is a little more than ReHLDS in total, and about
  12% less for each update sent.

## Faster scripts

The same work in a Pawn plugin and in a Lua script, in nanoseconds (billionths of a second):

<div class="charts">
<figure>
<figcaption><strong>Send a message</strong> To all players. Less is better.</figcaption>
<table style="--max:525"><tbody>
<tr style="--v:525"><th scope="row">AMX Mod X 1.10</th><td>525 ns</td></tr>
<tr class="ours" style="--v:216"><th scope="row">tinyhlds</th><td>216 ns</td></tr>
</tbody></table>
</figure>
<figure>
<figcaption><strong>Find objects near a point</strong> As for an explosion. Less is better.</figcaption>
<table style="--max:1528"><tbody>
<tr style="--v:1528"><th scope="row">AMX Mod X 1.10</th><td>1528 ns</td></tr>
<tr class="ours" style="--v:814.7"><th scope="row">tinyhlds</th><td>815 ns</td></tr>
</tbody></table>
</figure>
<figure>
<figcaption><strong>Read a player's money</strong> Less is better.</figcaption>
<table style="--max:24"><tbody>
<tr style="--v:24"><th scope="row">AMX Mod X 1.10</th><td>24 ns</td></tr>
<tr class="ours" style="--v:11.9"><th scope="row">tinyhlds</th><td>12 ns</td></tr>
</tbody></table>
</figure>
<figure>
<figcaption><strong>Store and read a value by name</strong> As for the points of a player. Less is better.</figcaption>
<table style="--max:112"><tbody>
<tr style="--v:112"><th scope="row">AMX Mod X 1.10</th><td>112 ns</td></tr>
<tr class="ours" style="--v:2.7"><th scope="row">tinyhlds</th><td>2.7 ns</td></tr>
</tbody></table>
</figure>
</div>

Of 46 kinds of work, 39 are faster in tinyhlds, most of them two times or more, and 3 take the
same time. Lists of players, and calls and events between plugins, are slower. So is the call
of a plugin itself (174 against 66 nanoseconds), because tinyhlds times every plugin and stops
one that takes too long.

[How all of this was measured](contributing/speed.md#compared-with-other-servers), with every
number.

## Easier to mod

| | ReHLDS + ReGameDLL + AMX Mod X | tinyhlds |
|---|---|---|
| To install | an engine, a game library, Metamod and AMX Mod X | one program and its `cstrike` folder |
| Language | Pawn, compiled before use | Lua, no compiling |
| Try a change | compile, then change the map | `th reload name`, in the running game |
| A plugin that takes too long | the server waits for it | it is paused, and the log names it |
| Game data | by name, some of it by offsets | by name, 460 names |
| Web requests | with an extra module | built in |
| Databases | SQLite and MySQL, the server waits for a query unless it is a threaded one | SQLite and MySQL, the server never waits |
| Help in the editor | made by the community | comes with it, for every function and event |

A whole mod can be this short. It gives back health for each kill:

<!-- example: reward | expect: rewarded player -->
```lua
hl.on_post_killed(function(victim, inflictor, killer)
  if killer ~= victim and hl.classname(killer) == "player" then
    hl.set(killer, "health", math.min(hl.get(killer, "health") + 20, 100))
    hl.chat(killer, "+20 health")
    hl.log("rewarded player " .. killer)
  end
end)
```

You have more than 300 [events](lua/index.md#events) to react to and more than 350
[functions](lua/index.md) to call. Admins, votes, menus, statistics, map voting and deathmatch
are [ready plugins](server/addons.md).

## When the others are the better choice

- **You depend on existing plugins.** AMX Mod X has thousands, and they do not run here. They
  have to be [rewritten in Lua](mods/moving-over.md).
- **You want what is proven.** The others have run public servers for many years. tinyhlds is
  new.

## Where to go

| You want to | Read |
|---|---|
| run a server | [Install and start](start/install.md) |
| set up admins and plugins | [Add-ons](server/addons.md) |
| write a mod | [Set up and write your first script](mods/setup.md) |
| look up a function or an event | [Lua API](lua/index.md) |
| change tinyhlds itself | [Build from source](contributing/building.md) |

tinyhlds holds no files of the game. You need a copy of the Counter-Strike 1.6 server files,
which Steam gives away for free. It is not made or endorsed by Valve.
