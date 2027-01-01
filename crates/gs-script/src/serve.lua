-- What another plugin calls in place of the function `fn`: the plain arguments are in memory,
-- and so are plain results. It is loaded anew for each function, as LuaJIT compiles the code
-- once for all functions that are made of it.
local fn, count, arg, answer, held = ...

return function()
  local n = count()
  if n == 0 then
    if answer(fn()) then return held() end
  elseif n == 1 then
    if answer(fn((arg(0)))) then return held() end
  elseif n == 2 then
    if answer(fn((arg(0)), (arg(1)))) then return held() end
  elseif n == 3 then
    if answer(fn((arg(0)), (arg(1)), (arg(2)))) then return held() end
  elseif answer(fn((arg(0)), (arg(1)), (arg(2)), (arg(3)))) then
    return held()
  end
end
