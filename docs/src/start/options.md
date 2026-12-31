# Start options

`-` options are read once, at the start. `+` runs a console command at the start, such as
`+map de_dust2` or `+sys_ticrate 1000`. They are the options of `hlds_linux`. One that the
server does not know is ignored.

| Option | Default | Meaning |
|---|---|---|
| `-game <folder>` | `cstrike` | The game folder. |
| `+ip <address>` | all addresses | The address to listen on. `-ip` does nothing, as in the original. |
| `-port <number>` | 27015 | The UDP port. |
| `-maxplayers <number>` | 6 | Places on the server, at most 32. |
| `+map <name>` | | The first map. |
| `-pidfile <file>` | | Write the process number to this file. |
| `-condebug` | | Also write the console to `cstrike/qconsole.log`. |
| `-insecure`, `-nomaster`, `-sport <port>` | | See [The connection to Steam](../server/steam.md). |

Options of tinyhlds alone:

| Option | Default | Meaning |
|---|---|---|
| `+maxfps <number>` | off | Frames a second, whatever `sys_ticrate` a config sets. |
| `--hlds-timing` | off | Frame times as `hlds_linux` has them; see below. |
| `--send-workers <number>` | cores less 2, from 1 to 2 | Threads that prepare the data for the players. |
| `--pin-sim <core>` | off | Keep the game on this processor core. |
| `--scripts <folder>` | off | Also load every `.lua` file of a folder, to try scripts. |
| `--plugins <folder>` | off | Load [C plugins](../mods/native.md). |
| `--stats` | off | Print frame times. |

## Frames a second

The server runs as many frames as `sys_ticrate` asks for: 100, or 1000 with
`+sys_ticrate 1000`. More frames cost more processor time; on
Windows, 1000 keeps one core busy. `hlds_linux` gives fewer than
asked, about 94 for 100. `--hlds-timing` brings that back, for a server that must behave
exactly the same.
