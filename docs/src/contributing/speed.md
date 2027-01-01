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
nanoseconds for one piece of work, less is better. They are the median of 3 runs in turns on
1 January 2027, and of 8 runs for the handler. Differences below about 15% are inside the noise.

| Work | AMX Mod X | tinyhlds |
|---|---:|---:|
| **Language** | | |
| Whole number: multiply and take the remainder | 12 | 8.3 |
| Distance between two points | 54 | 2.7 |
| Call a function | 5.0 | 0.8 |
| Array: store and read a value | 9.0 | 8.0 |
| Growing array: add and read a value | 35 | 4.4 |
| Store and read a value by name | 101 | 3.3 |
| Random number | 26 | 5.4 |
| **Text** | | |
| Format a line with a name and two numbers | 111 | 112 |
| Join three texts | 74 | 36 |
| Find a text in a text | 24 | 12 |
| Compare two texts | 26 | 1.4 |
| Make lower case | 103 | 28 |
| Replace a word | 216 | 59 |
| Split off the first word | 136 | 163 |
| Text to number | 40 | 14 |
| Number to text | 103 | 77 |
| Regular expression, read a group | 306 | 145 |
| Phrase in the player's language | 191 | 50 |
| **Data of objects** | | |
| Read a whole number | 22 | 9.5 |
| Read a decimal number | 26 | 9.3 |
| Read a position | 35 | 8.5 |
| Read the class name | 51 | 26 |
| Write a whole number | 22 | 13 |
| Write a decimal number | 25 | 14 |
| Write a position | 31 | 15 |
| Does the object exist | 19 | 6.0 |
| **Players** | | |
| Read the health | 17 | 11 |
| Read the money | 24 | 14 |
| Write the money | 88 | 115 |
| Read the team | 39 | 14 |
| Is the player alive | 18 | 13 |
| Read the name | 26 | 28 |
| Read a setting of the player's game | 108 | 60 |
| List of the players, in a list that the script keeps | 109 | 24 |
| List of the players, in a new list | 109 | 149 |
| List of the players who are alive, in a list that the script keeps | 115 | 40 |
| List of the players who are alive, in a new list | 115 | 167 |
| **Map and game** | | |
| Distance from a player to an object | 31 | 26 |
| Speed in the direction a player looks | 61 | 32 |
| Line through the map | 615 | 478 |
| What is at a point (water, wall) | 98 | 65 |
| Find objects by class | 3559 | 1696 |
| Find objects near a point | 1334 | 726 |
| Read a server setting | 16 | 6.3 |
| Read the game time | 14 | 3.6 |
| Send a message to all players | 525 | 214 |
| **Between plugins** | | |
| Call a function of another plugin | 64 | 82 |
| Fire an event that another plugin hears | 105 | 82 |
| The server calls an empty handler | 80 | 85 |

- LuaJIT compiles a script to machine code while it runs, and reading or writing game data is
  part of that code. This is where most of the difference comes from.
- **Lists of players:** a new list for each question costs 95 to 115 nanoseconds in Lua before
  anything is written into it. So give [`hl.players`](../lua/players.md) a list that the script
  keeps, as a Pawn plugin does. The server notes who is in the game when a player joins or
  leaves, and does not look at every place each time.
- **Slower: a call to another plugin.** Each plugin has its own Lua state, and its time is
  measured exactly, so that the server can stop the one that takes too long. This needs the
  clock twice for each call. Without the clock a call takes 14 nanoseconds less, which is almost
  as fast as the call in Pawn. tinyhlds keeps the clock.
- An event and an empty handler are timed in the same way. Handlers of the same event share one
  look at the clock: the next starts when the one before ends. Both times of a handler move
  between 50 and 120 nanoseconds from run to run, so they are the same.
- Splitting text, and writing the money, which also sends it to the player, are slower too.
- Until 1 January 2027 this page gave 182 for the call and 230 for the event. They left out the
  time that the called plugin itself took, and were too low.
- A plugin that calls others very often is faster when it sends many values in one call.
