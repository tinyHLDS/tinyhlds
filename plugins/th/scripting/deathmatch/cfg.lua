-- settings.toml, read by section: each part hooks its own with "reload" (defaults), "read"
-- with the section's table, then "done", and "applied" once every section is in. A script
-- cannot write under configs, so what a menu changes is kept in the plugin's store and
-- laid over the file.
return function()
  local M = {}
  local hooks = {}
  M.store = hl.store("deathmatch")

  function M.hook(section, handler)
    hooks[section] = hooks[section] or {}
    table.insert(hooks[section], handler)
  end

  local function run(section, action, value)
    for _, handler in ipairs(hooks[section] or {}) do handler(action, value) end
  end

  -- file is a name under configs/plugins/deathmatch, without .toml. done(ok) comes later.
  function M.load(file, done)
    hl.timer(0.001, function()
      local data = hl.read_toml(file)
      if data then
        local kept = M.store:get("settings") or {}
        for section in pairs(hooks) do
          local value = data[section]
          for key, v in pairs(kept[section] or {}) do
            value = value or {}
            value[key] = v
          end
          run(section, "reload")
          if value then run(section, "read", value) end
          run(section, "done")
        end
        for section in pairs(hooks) do run(section, "applied") end
      end
      if done then done(data ~= nil) end
    end)
  end

  function M.write(player, section, key, value)
    local kept = M.store:get("settings") or {}
    kept[section] = kept[section] or {}
    kept[section][key] = value
    M.store:set("settings", kept, true)
    if player > 0 then hl.chat(player, "CSDM - configuration saved successfully") end
  end

  return M
end
