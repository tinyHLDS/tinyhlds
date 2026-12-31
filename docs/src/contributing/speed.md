# Speed

`scripts/perf.sh 32 60` starts the release build on de_dust2, joins 32 test clients for 60
seconds and prints these numbers. `TINYHLDS_PERF_GAME` names the `cstrike` folder with the game
files.

32 clients, 60 seconds, median of 3 runs in turns, on a computer with 6 cores (Linux 7.0):

| Players | Processor, % of one core | Memory, MB | 99 of 100 frames within |
|---|---:|---:|---:|
| shooting | 20.4 | 64 | 2.8 ms |
| standing | 20.0 | 67 | 2.6 ms |

- The clients are on the same computer, so the cost of a real network is not in it.
- `--send-workers` sets the threads that prepare the data for the clients. With 4 the frames
  are a little shorter and the processor use a little higher; 2 is the default.
- When 32 clients join in the same moment, the longest frame takes 42 to 59 ms. A single join
  takes 3 to 4 ms. Most of it is the compression of the first messages.
- Another memory allocator (`--features mimalloc`) gave no speed and used 23 MB more, so it is
  off.

`--stats` prints the frame times of a running server, split by its parts.

## Compared with other servers

These are the numbers of the [start page](../index.md). Every server had the same computer (6
cores, Linux 7.0), the same game files and settings, `de_dust2`, 32 slots, `sys_ticrate 100`
and `sv_maxupdaterate 100`. They ran one at a time and in turns.

| Name | What ran |
|---|---|
| HLDS | Valve's server from Steam (app 90) |
| ReHLDS | ReHLDS 3.15.0.896 with ReGameDLL 5.30.0.814 |
| AMX Mod X | the same with Metamod-R 1.3.0.149 and AMX Mod X 1.10.0.5493, its default plugins on |
| tinyhlds | the version of 31 December 2026, all its ready plugins loaded |

Median of 3 runs of 30 seconds:

| | HLDS | ReHLDS | AMX Mod X | tinyhlds |
|---|---:|---:|---:|---:|
| **32 test clients, shooting** | | | | |
| Memory, MB | 402 | 296 | 300 | 84 |
| Processor, % of one core | 30.4 | 21.4 | 22.2 | 24.6 |
| Frames per second | 95.8 | 93.9 | 93.0 | 100.0 |
| Updates per client and second | 71 | 71 | 68 | 93 |
| **32 bots** | | | | |
| Memory, MB | no bots | 125 | 127 | 52 |
| Processor, % of one core | no bots | 9.5 | 10.2 | 10.4 |
| Frames per second | no bots | 97.7 | 97.4 | 100.0 |
| **Empty, `sys_ticrate 1000`** (1 run) | | | | |
| Frames per second | 733 | 761 | 755 | 1000 |
| Processor, % of one core | 4.7 | 5.8 | 5.9 | 14.4 |

- Exact timing has a price: at 1000 frames per second an empty tinyhlds uses more processor
  time than the others. `--hlds-timing` gives the timing of HLDS back.
- Memory is what the system counts for the process (RSS), program files included.
- The clients are the test program of this repository, on the same computer. It is not a test
  over the internet with real players.

### Scripts

The same work in a Pawn plugin and in a Lua script, on `de_dust2` with 10 bots. The numbers are
nanoseconds for one piece of work, less is better. Those of tinyhlds are the median of 3 runs;
differences below about 15% are inside the noise.

| Work | AMX Mod X | tinyhlds |
|---|---:|---:|
| **Language** | | |
| Whole number: multiply and take the remainder | 12 | 8.0 |
| Distance between two points | 62 | 2.7 |
| Call a function | 5.0 | 0.8 |
| Array: store and read a value | 9.0 | 6.0 |
| Growing array: add and read a value | 36 | 4.0 |
| Store and read a value by name | 112 | 2.7 |
| Random number | 26 | 5.2 |
| **Text** | | |
| Format a line with a name and two numbers | 96 | 101 |
| Join three texts | 70 | 39 |
| Find a text in a text | 26 | 11 |
| Compare two texts | 28 | 1.4 |
| Make lower case | 118 | 26 |
| Replace a word | 298 | 56 |
| Split off the first word | 148 | 159 |
| Text to number | 45 | 15 |
| Number to text | 111 | 68 |
| Regular expression, read a group | 401 | 139 |
| Phrase in the player's language | 224 | 48 |
| **Data of objects** | | |
| Read a whole number | 22 | 10 |
| Read a decimal number | 27 | 10 |
| Read a position | 35 | 8.0 |
| Read the class name | 56 | 25 |
| Write a whole number | 22 | 10 |
| Write a decimal number | 23 | 13 |
| Write a position | 27 | 15 |
| Does the object exist | 19 | 6.1 |
| **Players** | | |
| Read the health | 17 | 10 |
| Read the money | 24 | 12 |
| Write the money | 91 | 91 |
| Read the team | 31 | 12 |
| Is the player alive | 19 | 9.9 |
| Read the name | 31 | 25 |
| Read a setting of the player's game | 128 | 64 |
| List of the players | 130 | 164 |
| List of the players who are alive | 175 | 212 |
| **Map and game** | | |
| Distance from a player to an object | 39 | 22 |
| Speed in the direction a player looks | 63 | 30 |
| Line through the map | 873 | 503 |
| What is at a point (water, wall) | 123 | 67 |
| Find objects by class | 3876 | 1730 |
| Find objects near a point | 1528 | 815 |
| Read a server setting | 16 | 6.9 |
| Read the game time | 15 | 3.3 |
| Send a message to all players | 525 | 216 |
| **Between plugins** | | |
| Call a function of another plugin | 76 | 182 |
| Fire an event that another plugin hears | 120 | 230 |
| The server calls an empty handler | 66 | 174 |

- LuaJIT compiles a script to machine code while it runs, and reading or writing game data is
  part of that code. This is where most of the difference comes from.
- **Not faster:** calls from one plugin to another, events, handlers and lists of players. Each
  plugin has its own Lua state, its time is measured, and it is stopped when it takes too long.
  That costs about 100 nanoseconds a call. A handler that runs for 32 players in each of 100
  frames a second costs 0.06% of one core before it does any work.
- A list of players is a new table each time, where a Pawn plugin fills an array it already has.
- A plugin that calls others very often is faster when it sends many values in one call.
