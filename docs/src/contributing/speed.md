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
