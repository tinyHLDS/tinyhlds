# Build from source

You need [Rust](https://rustup.rs) and a C compiler (for LuaJIT, SQLite and the voice codecs).
`rust-toolchain.toml` picks the right Rust version by itself.

```sh
git clone https://github.com/tinyHLDS/tinyhlds
cd tinyhlds
cargo build --release -p tinyhlds
```

The server is `target/release/tinyhlds`. It needs a game folder to run
([Install and start](../start/install.md)); copy `plugins/th` to `cstrike/addons/th` for the ready
plugins, and `dist/cstrike` over `cstrike` for the bots.

On Windows, install the "Desktop development with C++" part of the Visual Studio Build Tools
first. The result is `target\release\tinyhlds.exe`. The released Windows
build is made on Linux with MinGW (`mingw-w64` and the target `x86_64-pc-windows-gnu`).

## Features

| Feature | Default | What it adds |
|---|---|---|
| `scripts` | on | Lua plugins |
| `database` | on | `hl.database`, with SQLite and MySQL |
| `dynplugins` | off | [C plugins](../mods/native.md) from `--plugins` (Linux) |
| `plugins` | off | the Rust example plugins |
| `mimalloc` | off | another memory allocator |

## Other systems

`scripts/xbuild.sh` builds for these targets and runs the result where it can:

| Target | For |
|---|---|
| `x86_64-unknown-linux-musl` | any 64-bit Linux, as one static file |
| `aarch64-unknown-linux-musl` | Raspberry Pi and other 64-bit ARM |
| `armv7-unknown-linux-musleabihf` | 32-bit ARM |
| `aarch64-linux-android` | Android |
| `aarch64-apple-ios` | iOS (the library only) |

A static file cannot load C plugins or the Steam library. The comments at the top of the
script name the tools it needs. The Android app is in `platform/android`, with its own
README.

## This site

The site is made with [Starlight](https://starlight.astro.build). With
[Node.js](https://nodejs.org) 24 or newer, this shows it and follows your changes:

```sh
cd docs
npm ci
npm run dev
```

The pages are plain Markdown in `docs/src`, and `SUMMARY.md` there is the menu. The site around
them is in `docs/site` and `docs/astro.config.mjs`. The Lua API pages and the editor file `hl.d.lua` are written from
the code. After a change to an event, a function or `reference_docs.toml`, write them again:

```sh
TH_UPDATE_DOCS=1 cargo test -p gs-script reference
```

A test fails when they are out of date. A push to `master` publishes the site.
