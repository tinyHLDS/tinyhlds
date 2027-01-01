/* Whether the Lua code that called the running C function takes its results. LuaJIT knows
 * this from the call instruction, and its API has no function for it. */

#define LUA_CORE

#include "lj_obj.h"
#include "lj_bc.h"
#include "lj_frame.h"
#include "lj_vm.h"

/* 0 when the call is a statement, such as `event:fire(1)`. 1 when it is not, or not known. */
int tinyhlds_results_wanted(lua_State *L)
{
  const TValue *frame = L->base - 1;
  const BCIns *pc;
  if (frame_islua(frame)) {
    pc = frame_pc(frame);
#if LJ_HASJIT
  } else if (frame_iscont(frame) && 
             (uintptr_t)frame_contv(frame) == (uintptr_t)contptr(lj_cont_stitch)) {
    /* A call from compiled code, which goes on after it. */
    pc = frame_contpc(frame);
#endif
  } else {
    return 1;
  }
  return !((bc_op(pc[-1]) == BC_CALL || bc_op(pc[-1]) == BC_CALLM) && bc_b(pc[-1]) == 1);
}
