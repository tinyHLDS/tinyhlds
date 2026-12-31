# Contributing

Bug reports, plugins, translations and code are welcome.

- **A bug:** open an issue with the version (type `version` in the server console), your
  system, the map, the plugins that ran (`th plugins`) and what happened. If the original server behaves
  differently, say how.
- **A security problem:** see [SECURITY.md](SECURITY.md). Do not open an issue.
- **A change:** open a pull request with one topic. For a big one, open an issue first.

Before a pull request:

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

A fix needs a test that fails without it. tinyhlds behaves like the original server, so a
change that players could notice needs a reason
([What is different](docs/src/server/differences.md)).

Do not add files of Valve, code from a leaked source, or anything whose license does not allow
it. [How it is built](docs/src/contributing/architecture.md) and
[Tests](docs/src/contributing/testing.md) help you find your way.
