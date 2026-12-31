# Tests

```sh
cargo test -p gs-script      # one part
cargo test --workspace       # all of it
scripts/check_all.sh         # everything a change must pass before it is merged
```

The tests need no game files. The maps they use are our own (`testdata/maps`), made by
`scripts/make_testmaps.py`. A few tests check more with real files and stop early without them:

| Variable | Names |
|---|---|
| `TINYHLDS_GAME_DIR` | a `cstrike` folder |
| `TINYHLDS_DE_DUST2` | the file `de_dust2.bsp` |
| `TINYHLDS_PLAYER_MODELS` | a folder with the player models |

## Recorded answers

`testdata/recorded` holds what the original gave for thousands of questions: traces, movement,
visibility, network packets, random numbers, paths. The tests ask tinyhlds the same questions and
want the same answers, most of them bit for bit. Never change a recording to make a test pass.

## What a change needs

- **A fix** comes with a test that fails without it.
- **A changed event, function or value** needs the API pages written again
  ([This site](building.md#this-site)).
- **An example in the guide** runs in the tests. The comment above a `lua` block says what the
  test does with it, such as `<!-- example: clock | send: clock | expect: told the time -->`.

## Longer runs

| Tool | What it does |
|---|---|
| `scripts/fuzz.sh 60` | Sends damaged packets and files to everything that reads them. |
| `scripts/dm_bots.sh 60` | Deathmatch with 32 bots; prints kills, script errors and frame times. |
| `scripts/perf.sh 32 60` | Measures the server with 32 test clients ([Speed](speed.md)). |
