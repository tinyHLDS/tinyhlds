# Sharing between plugins

## Libraries

`hl.provide(name, functions)` offers functions to other plugins, and `hl.use(name)`
takes them. Only plain values pass: numbers, texts, booleans, tables of them and
handles, up to 16 tables deep. A call that fails, or whose plugin is paused or gone,
raises an error that `pcall` catches. `plugin.toml` in the plugin's folder orders the
load: `needs = ["bank"]` (a plugin or a library), `wants = [...]` when it can do
without, and `provides = ["bank"]`. Plugins that need each other in a circle do not
load. `hl.use(name, { optional = true })` gives nil when nobody offers the library.
Inside an offered function, or a listener of an event, `hl.caller()` names the plugin that
called or fired. A `<library>.d.lua` file beside the script describes the library to
editors; [A plugin others add to](library-example.md) is a whole example.

C plugins cannot offer or use these libraries. They are not plugins of `addons/th`:
they come from `--plugins`, load before the scripts and have no part in `needs` and
`provides`.

<!-- addon-example: bank | expect: bank: ready -->
```lua
local money = {}
hl.provide("bank", {
  add = function(name, n)
    hl.log("bank: asked by " .. hl.caller())
    money[name] = (money[name] or 0) + n
    return money[name]
  end,
})
hl.log("bank: ready")
```

<!-- addon-example: shop | console: buy | expect: bank: asked by shop;shop: ann has 5;shop: sold, told by stock;shop: 2 -->
```lua
local bank = hl.use("bank")
local bought = hl.event("bought", { stop = true })
hl.command{ name = "buy", places = { "server" }, run = function()
  hl.log("shop: ann has " .. bank.add("ann", 5))
  local answers = bought:fire("ann")
  hl.log("shop: sold, told by " .. answers[1].plugin)
  hl.shared.sold = (hl.shared.sold or 0) + 1
  hl.log("shop: " .. #hl.plugin_info("bank").provides + hl.shared.sold)
end }
```

## Events and shared values

`hl.event(name, opts):fire(...)` calls every `hl.on_event(name, fn, { priority = n })`,
higher first, and gives their answers and whether one stopped it with
`return hl.BLOCK, value`. `hl.shared.name` is a value all plugins see; it is copied
when set and read, so set it again to change it. `hl.plugins()` lists the plugins with
their state.

<!-- addon-example: stock | expect: stock: listening -->
```lua
hl.on_event("bought", function(name) return name .. " noted" end, { priority = 1 })
hl.log("stock: listening")
```
