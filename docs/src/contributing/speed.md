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

The same work in a Pawn plugin and a Lua script, once per frame. The time is what the process
used more than without the work, in microseconds, median of 5 runs. Differences below about 50
are inside the noise:

| Work in one run | AMX Mod X | tinyhlds |
|---|---:|---:|
| Decimal maths: 20,480 distances between points | 1050 | 74 |
| Look up by name: store and read 1,280 values (Trie and Lua table) | 201 | 30 |
| Whole numbers: 20,000 multiplications with a remainder | 273 | 217 |
| Text: 500 formatted lines | 87 | 114 |
| Game data: read 512 values of objects | 46 | 68 |
