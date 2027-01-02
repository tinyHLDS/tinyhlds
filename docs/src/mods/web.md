# Web pages

A page of HTML in the information window, with buttons that come back to your
plugin: a shop, statistics, settings. All functions: [Web pages](../lua/web.md).

## Turn them on

The server serves the pages itself. The owner names an address and a TCP port in
`addons/th/configs/web.toml` and opens that port in the firewall:

```toml
listen = "192.0.2.1:8080"
```

Add `url` when players reach it in another way, such as by a name or through a
proxy with https:

```toml
listen = "127.0.0.1:8080"
url = "https://play.example.org/panels"
```

The proxy runs on the same machine, and limits the connections of each address.

`th reload configs` reads the file again. Without `listen` the pages close.

## A shop

<!-- addon-example: webshop | expect: webshop: web pages are off -->
```lua
local points = {}

local page = hl.web.page {
  title = "Shop",
  html = function(player)
    local name = hl.web.escape(hl.player_info(player).name)
    return "<h1>Hello " .. name .. "</h1><p>Points: " .. (points[player] or 5) .. [[</p>
      <form method="post">
        <button name="buy" value="health">100 health, 2 points</button>
      </form>]]
  end,
  on_submit = function(player, form)
    local have = points[player] or 5
    if form.buy == "health" and have >= 2 and hl.get(player, "health") > 0 then
      points[player] = have - 2
      hl.set(player, "health", 100)
    end
  end,
}

hl.on_client_disconnect(function(player) points[player] = nil end)
hl.command{ name = "shop", places = { "chat" }, help = "Opens the shop.",
  run = function(player)
    local shown, why = page:show(player)
    if not shown then hl.reply(player, why) end
    return true
  end }

local on, why = hl.web.is_on()
if not on then hl.log("webshop: " .. why) end
```

After `on_submit` the page is made again and the player sees the new points.
Return a text from `on_submit` to show another page.

## Good to know

- **Check what comes in.** A player can send any form, not only your buttons. Look
  at prices, rights and whether the player is alive in `on_submit`.
- **Escape names.** Put `hl.web.escape` around names and everything players wrote.
- A link belongs to one player and works for 10 minutes (`minutes`). It closes when
  the player leaves or the map ends.
- Over `http://`, others on the same network can read a page. Ask for no passwords.
- Scripts in a page do not run without `scripts = true`. Pictures may come from any
  address, styles go into the page itself.
- A page does not change by itself. `page:update(player)` sets what the next load
  shows; `<meta http-equiv="refresh" content="5">` in the page loads it every 5
  seconds. A page can be loaded 120 times a minute.
- A mistake in `on_submit` is logged and the player reads that something went wrong.
- The server cannot close the window, only the player can.
- Have a plain `hl.menu` for servers where `hl.web.is_on()` is nil.
