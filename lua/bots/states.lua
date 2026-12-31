--- The states of a bot, and how it goes from one to the next.
---
--- A state is a table with a `name` and the functions `enter`, `update` and `exit`, any of
--- which may be missing.

local bots = ...

local cx, me, body, host = bots.cx, bots.me, bots.body, bots.host
local Mind = bots.Mind

--- The numbers of the states.
bots.IDLE, bots.BUY, bots.HUNT, bots.MOVE_TO, bots.HIDE = 1, 2, 3, 4, 5
bots.PLANT_BOMB, bots.DEFUSE, bots.ESCAPE_FROM_BOMB, bots.FETCH_BOMB = 6, 7, 8, 9
bots.FOLLOW, bots.USE_ENTITY, bots.INVESTIGATE_NOISE = 10, 11, 12

local states = {}
for number = 1, bots.INVESTIGATE_NOISE do
    states[number] = {}
end
bots.states = states

--- This method is the ONLY legal way to change a bot's current state
function Mind:set_state(number)
    if me.bot_freeze ~= 0 and number ~= bots.IDLE then
        return
    end
    local new = states[number]
    if me.is_watched then
        host.print(cx, "SetState: " .. states[self.state].name .. " -> " .. new.name .. "\n")
    end
    -- if we changed state from within the special Attack state, we are no longer attacking
    if body.is_attacking then
        self:stop_attacking()
    end
    local old = states[self.state]
    if old.exit then
        old.exit(self)
    end
    if new.enter then
        new.enter(self)
    end
    self.state = number
    body.state = number
    self.state_timestamp = me.time
end

function Mind:idle()
    self.task = bots.TASK_SEEK_AND_DESTROY
    self:set_state(bots.IDLE)
end

--- The route of the original is not here, because MoveToState never looks at it.
function Mind:move_to(x, y, z)
    self.move_x, self.move_y, self.move_z = x, y, z
    self:set_state(bots.MOVE_TO)
end

function Mind:hunt()
    if me.bot_freeze == 0 then
        self:set_state(bots.HUNT)
    end
end

--- Runs, unless the bot lurks with its knife late in the round.
function Mind:walk_or_run()
    if self:is_using_knife() and self:is_well_past_safe() and not self:is_hurrying() then
        self:walk()
    else
        self:run()
    end
end

function Mind:is_busy()
    return body.is_attacking
        or self.state == bots.BUY
        or self.state == bots.DEFUSE
        or self.task == bots.TASK_PLANT_BOMB
        or self.task == bots.TASK_RESCUE_HOSTAGES
        or self.task == bots.TASK_MOVE_TO_SNIPER_SPOT
        or self.task == bots.TASK_SNIPING
end

function Mind:fetch_bomb()
    self:set_state(bots.FETCH_BOMB)
end

function Mind:defuse_bomb()
    self:set_state(bots.DEFUSE)
end
