<!-- Made by the test of crates/gs-script/src/reference.rs; do not edit. -->

# Web pages

Pages with buttons in the information window. Off until the owner names an address. Guide: [Web pages](../mods/web.md).

## web

```lua
hl.web
```

Pages in the information window, with buttons that come back to the plugin.

## hl.web.page

```lua
hl.web.page(spec: table) -> Page
```

A page for the information window. In spec: html (a text, or a function(player, page) that gives one each time the page is shown), on_submit(player, form, page), title, minutes (10) until the link closes, and scripts=true, without which nothing in a page runs. form has the fields of a &lt;form method=post> as texts, by name: a player can send anything, so check them. What on_submit returns is the page from then on; without a text, html makes it again. At most 128 KiB, and 256 open pages for a plugin.

## hl.web.is_on

```lua
hl.web.is_on() -> boolean?, string?
```

Whether the owner turned web pages on, or nil and why not.

## hl.web.escape

```lua
hl.web.escape(text: any) -> string
```

A text that stands in a page as it is. Use it for every name and everything a player wrote.

## Page:show

```lua
Page:show(player: integer) -> boolean?, string?
```

Opens the page for a player, or gives nil and why not. It closes when the player leaves, and with the map.

## Page:link

```lua
Page:link(player: integer) -> string?, string?
```

The same page as a link, for a player to open elsewhere. It works for whoever has it. A new link closes the last one.

## Page:update

```lua
Page:update(player: integer, html: string?) -> boolean
```

What the page shows when the player loads it again. Without a text, html makes it.

## Page:is_open

```lua
Page:is_open(player: integer) -> boolean
```

Whether the player has a link that works.

## Page:close

```lua
Page:close(player: integer)
```

Ends the player's link. The window stays until the player closes it.
