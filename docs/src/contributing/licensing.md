# License

The code of tinyhlds is under the MIT license (`LICENSE`), with one limit that comes from its
origin. This page explains it. It is not legal advice.

- tinyhlds follows the code of the two open projects that `NOTICE.md` names. They are MIT
  "unless otherwise noted".
- Some of their files carry the header of Valve's Half-Life SDK instead, mostly the shared
  definitions of entities, movement and the engine interface. That license allows
  **non-commercial** use, to make things for Valve's games.
- Code that follows those files keeps those terms. The MIT license of the two projects covers
  the work of their contributors, not the rights of Valve.

One plugin has a license of its own: deathmatch is a Lua version of CSDM, under the GNU GPL,
version 2 or later. Who shares a changed version of it must share its source under the GPL.

What this means:

| You want to | |
|---|---|
| run a server, change the code, share it for free | Yes. Keep `LICENSE` and `NOTICE.md` with it. |
| write your own mods and share them | Yes. What you write is yours. |
| sell tinyhlds, or ship it in a paid app | Ask Valve for permission first, or a lawyer. |

There are no files of Valve in this repository or in a release: no maps, models, sounds or
game libraries. Do not add any.

`NOTICE.md` has the license texts of the two projects and of the C libraries. A release also has
`THIRD-PARTY-LICENSES.txt`, with those of every Rust library in it.
