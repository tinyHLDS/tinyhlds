-- `hl.web`: pages in the window of the message of the day, with buttons that come back to
-- the plugin. `core` is what Rust gives only to this file.
local hl, core = ...

local type, pairs, tostring = type, pairs, tostring
local setmetatable, pcall, error, next = setmetatable, pcall, error, next
local userid = hl.userid

local function need(ok, what, level)
  if not ok then error("hl.web." .. what, level or 3) end
end

local web = {}
hl.web = web

local MARKS = { ["&"] = "&amp;", ["<"] = "&lt;", [">"] = "&gt;", ['"'] = "&quot;", ["'"] = "&#39;" }

-- A text that stands in a page as it is, whatever it holds.
function web.escape(text)
  return (tostring(text):gsub("[&<>\"']", MARKS))
end

function web.is_on() return core.is_on() end

local pages, count = {}, 0
-- The open pages: page number, then player, then the user id of who has it.
local open = {}
local clock

local function forget(id, p)
  core.close(id, p)
  open[id][p] = nil
  if not next(open[id]) then open[id] = nil end
end

local function text_of(page, p)
  local html = page.html
  if type(html) == "function" then html = html(p, page) end
  need(type(html) == "string", "page: html is a text, or a function that gives one", 4)
  return html
end

local function heard(page, p, form)
  local html = page.on_submit and page.on_submit(p, form, page)
  local id = page.id
  if not (open[id] and open[id][p]) then return end
  if type(html) ~= "string" then html = text_of(page, p) end
  core.update(id, p, html)
end

local function tick()
  for id, people in pairs(open) do
    for p, user in pairs(people) do
      if userid(p) ~= user then forget(id, p) end
    end
  end
  for _ = 1, 8 do
    local id, p, user, form = core.next()
    if not id then break end
    if open[id] and open[id][p] == user then
      local ok, e = pcall(heard, pages[id], p, form)
      if ok then core.done() else hl.log("error: " .. tostring(e)) end
    end
  end
  if not next(open) then
    hl.cancel_timer(clock)
    clock = nil
  end
end

local Page = {}
Page.__index = Page

local OPTIONS = { html = true, on_submit = true, title = true, minutes = true, scripts = true }

function web.page(spec)
  need(type(spec) == "table", "page: a table with html is expected")
  for k in pairs(spec) do need(OPTIONS[k], "page: unknown option " .. tostring(k)) end
  need(type(spec.html) == "string" or type(spec.html) == "function",
    "page: html is a text, or a function that gives one")
  need(spec.on_submit == nil or type(spec.on_submit) == "function",
    "page: on_submit is a function")
  local minutes = spec.minutes or 10
  need(type(minutes) == "number" and minutes > 0 and minutes <= 1440, "page: minutes is up to 1440")
  count = count + 1
  local page = setmetatable({ id = count, html = spec.html, on_submit = spec.on_submit,
    title = spec.title, minutes = minutes, scripts = spec.scripts and true or false }, Page)
  pages[count] = page
  return page
end

local function player_of(p, what)
  if type(p) == "userdata" then p = hl.ent(p) end
  need(type(p) == "number" and p % 1 == 0 and p >= 1 and p <= hl.max_clients() and userid(p),
    what .. ": no such player", 4)
  return p
end

-- A link of the player's own. What it gives away is the page, so it goes to nobody else.
function Page:link(player)
  player = player_of(player, "Page:link")
  local id, user = self.id, userid(player)
  local link, why = core.open(id, player, user, text_of(self, player), self.minutes * 60,
    self.scripts)
  if not link then return nil, why end
  open[id] = open[id] or {}
  open[id][player] = user
  clock = clock or hl.timer(0.05, tick, true)
  return link
end

function Page:show(player)
  player = player_of(player, "Page:show")
  local link, why = self:link(player)
  if not link then return nil, why end
  -- A game's window opens a text that is a plain address; another one goes through a page.
  if link:sub(1, 7) ~= "http://" then
    link = '<html><head><meta http-equiv="refresh" content="0;url=' .. link .. '"></head></html>'
  end
  hl.motd(player, link, self.title)
  return true
end

function Page:update(player, html)
  player = player_of(player, "Page:update")
  need(html == nil or type(html) == "string", "Page:update: html is a text")
  return core.update(self.id, player, html or text_of(self, player))
end

function Page:is_open(player)
  local people = open[self.id]
  return people ~= nil and people[player] ~= nil and people[player] == userid(player)
end

function Page:close(player)
  if self:is_open(player) then forget(self.id, player) end
end

-- The plugin or its map ends, and the clock with it.
return function()
  core.close(0, 0)
  if clock then hl.cancel_timer(clock) end
  open, clock = {}, nil
end
