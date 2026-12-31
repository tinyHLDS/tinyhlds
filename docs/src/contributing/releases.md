# Releases

A release has builds for Windows and Linux (both 64-bit) and the plugins with everything they
need:

| File | What is in it |
|---|---|
| `tinyhlds-<version>-linux-x86_64.tar.gz` | the server for Linux, plugins, configs, modding files |
| `tinyhlds-<version>-windows-x86_64.zip` | the same with the server for Windows |
| `tinyhlds-<version>-plugins.zip` | plugins, configs and modding files without the server |
| `SHA256SUMS` | the checksums of the three |

The Linux build runs on any system with glibc 2.35 or later (Ubuntu 22.04, Debian 12).

## When

The `release` workflow runs on the first day of each month, and makes no release when nothing has
changed since the last one. To release at another time, open the Actions tab, choose `release` and
press "Run workflow". Leave the version empty for the usual name. Switch "Publish it" off to only
try the build.

A release is named by its date, such as `v2027.01.01`; a second one on the same day gets `-2`.
The text of a release lists the changes since the last one. The server shows this name in `status`
and `meta`: the workflow builds it with `TINYHLDS_VERSION` set to the name.

## What goes in

`scripts/package.py` puts the archives together from the repository:

| Folder | Goes to |
|---|---|
| `plugins/th` | `cstrike/addons/th`, without `configs`: the server writes those itself, so an update never replaces an owner's settings |
| `dist/cstrike` | `cstrike` |
| `plugins/scripts`, `plugins/example-c`, `include` | `modding` |

To ship a new file with the next release, such as a sound, a model or a config, put it in
`dist/cstrike` under the path it has in the game folder, for example
`dist/cstrike/sound/zombie/bite.wav`. Only add files you may share: nothing made by Valve.

Try the packaging on your own computer:

```sh
cargo build --release -p tinyhlds --features dynplugins
scripts/package.py --version test --out target/dist --linux target/release/tinyhlds
```
