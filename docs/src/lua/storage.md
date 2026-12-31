<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Kept values and databases

Values that outlive a restart. Guide: [Keeping and fetching data](../mods/data.md).

## store

```lua
hl.store(name: string) -> hl.Store
```

Named values kept across restarts, shared by all plugins that use the name: get(key) gives the value and when it was last set; set(key, value, keep) (keep: never pruned; nil removes); touch, remove, prune(age in seconds), keys(start). Open it while the script loads.

## database

```lua
hl.database(name: string) -> hl.Database
```

A database of configs/databases.toml. query(sql, values, done) and transaction(queries, done) return at once and call done(result, err) on a later frame; values are bound, never part of the text; escape(text) for text that has to be.

## Store:get

```lua
Store:get(key: string) -> any, integer?
```

The value and when it was last set.

## Store:set

```lua
Store:set(key: string, value: any, keep: boolean?) -> boolean?
```

Keeps a value; nil removes it; keep: never pruned.

## Store:touch

```lua
Store:touch(key: string) -> boolean
```

Makes a value new.

## Store:remove

```lua
Store:remove(key: string) -> boolean
```

Removes a value.

## Store:prune

```lua
Store:prune(age: integer) -> integer
```

Removes what was not set for age seconds.

## Store:keys

```lua
Store:keys(start: string?) -> string[]
```

The keys that begin with start.

## Database:query

```lua
Database:query(sql: string, values: table?, done: fun(result: table?, err: string?)?) -> boolean?
```

Runs a query; result has rows, columns, affected, insert_id and sets.

## Database:transaction

```lua
Database:transaction(queries: table, done: fun(results: table[]?, err: string?)?) -> boolean?
```

Runs all queries or none.

## Database:escape

```lua
Database:escape(text: string) -> string?
```

The text made safe between quotes.
