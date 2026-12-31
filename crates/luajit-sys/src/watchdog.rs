//! The deadline watchdog. One thread for the process, started on the first script, watches
//! every live script. A call arms a deadline on its script, and only writes that script's
//! state: it never signals the thread. While at least one script is loaded, the thread wakes
//! at the shortest tick of the loaded scripts and fires any whose armed deadline has passed.
//! The fire sets a count hook on that script's state, and the hook raises an error on the sim
//! thread. It raises it again at each instruction until the call returns, so a script cannot
//! go on by catching the error. Only an `xpcall` handler could: LuaJIT runs it without hooks,
//! so a script under this watchdog must not have `xpcall`.
//!
//! The deadline is in time that the sim thread ran. When the hook finds that the machine was
//! busy with something else, it gives the script the rest of its time. A call reads no clock:
//! the watchdog does, the first time it sees the call armed, and counts from there. So a call
//! shorter than a tick costs two uncontended locks. With no script loaded the thread blocks on
//! the condvar, and only `register` and `unregister` wake it.
//!
//! So a call is stopped within its deadline plus two ticks of the sim thread's time. Arm, fire
//! and disarm take the script's `Guard` lock, so a late fire never reaches the next call:
//! disarm clears the deadline and any hook the fire set.

use std::ffi::c_char;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, Weak};
use std::time::{Duration, Instant};

use crate::{
    lua_Debug, lua_State, lua_error, lua_getfield, lua_pushlstring, lua_sethook, lua_settop,
    lua_touserdata, LUA_MASKCOUNT, LUA_REGISTRYINDEX,
};

/// The deadline state of one script. Shared by the script and the watchdog.
pub struct Guard {
    state: Mutex<GuardState>,
    /// How late the deadline may fire.
    tick: Duration,
}

#[derive(Default)]
struct GuardState {
    /// The script's state, 0 when the state is closed.
    lua: usize,
    /// A call runs whose hook the watchdog has not set yet.
    armed: bool,
    /// Since when the call waits for one into another script. It is not counted meanwhile.
    waits: Option<Instant>,
    /// None until the watchdog has seen the call.
    deadline: Option<Instant>,
    /// How long the call may run, the CPU clock of the thread that runs it, and that
    /// clock's time where the count starts. None until the watchdog has read it.
    allowed: Duration,
    clock: Option<Clock>,
    began: Option<Duration>,
    /// The watchdog set the hook, and it is still there.
    fire: bool,
    /// The hook raised the deadline error for the current call.
    hit: bool,
}

impl GuardState {
    /// Takes the hook away that the watchdog set.
    fn unhook(&mut self) -> bool {
        let fired = std::mem::take(&mut self.fire);
        if fired && self.lua != 0 {
            // SAFETY: `lua` is the state this guard armed; `close` clears it under this
            // lock before the state is closed, and this call runs on the sim thread.
            unsafe { lua_sethook(self.lua as *mut lua_State, None, 0, 0) };
        }
        fired
    }

    /// What the call may still run. None when its time is over.
    fn rest(&self) -> Option<Duration> {
        let used = cpu_time(self.clock?)?.checked_sub(self.began?)?;
        self.allowed
            .checked_sub(used)
            .filter(|rest| !rest.is_zero())
    }
}

/// Whether the watchdog can read another thread's CPU time. Where it cannot, `arm` reads it.
const LAZY: bool = cfg!(any(target_os = "linux", target_os = "android", windows));

#[cfg(unix)]
type Clock = libc::clockid_t;
#[cfg(windows)]
type Clock = crate::win::Clock;

/// The CPU clock of this thread. Making its name is no system call.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn thread_clock() -> Option<Clock> {
    let mut clock = 0;
    // SAFETY: the thread is the running one, and the call only writes to `clock`.
    let status = unsafe { libc::pthread_getcpuclockid(libc::pthread_self(), &mut clock) };
    (status == 0).then_some(clock)
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
fn thread_clock() -> Option<Clock> {
    Some(libc::CLOCK_THREAD_CPUTIME_ID)
}

#[cfg(windows)]
use crate::win::{cpu_time, thread_clock};

/// The time on a thread's CPU clock, where the system tells it.
#[cfg(unix)]
fn cpu_time(clock: Clock) -> Option<Duration> {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the call only writes to `time`; a clock of a gone thread is an error.
    let status = unsafe { libc::clock_gettime(clock, &mut time) };
    (status == 0).then(|| Duration::new(time.tv_sec as u64, time.tv_nsec as u32))
}

impl Guard {
    /// A guard whose deadline fires at most `tick` late. The thread wakes this often.
    pub fn new(tick: Duration) -> Guard {
        Guard {
            state: Mutex::default(),
            tick,
        }
    }

    fn lock(&self) -> MutexGuard<'_, GuardState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Forgets the state before it is closed, so a late fire cannot touch it.
    pub fn close(&self) {
        let mut s = self.lock();
        s.lua = 0;
        s.armed = false;
        s.fire = false;
    }
}

struct Watch {
    /// The registered guards. Its lock is also the condvar's lock.
    list: Mutex<Vec<Weak<Guard>>>,
    /// Signalled by `register` and `unregister` only.
    cv: Condvar,
}

static WATCH: OnceLock<&'static Watch> = OnceLock::new();

fn watch() -> &'static Watch {
    WATCH.get_or_init(|| {
        let w: &'static Watch = Box::leak(Box::new(Watch {
            list: Mutex::new(Vec::new()),
            cv: Condvar::new(),
        }));
        std::thread::Builder::new()
            .name("gs-script-watchdog".into())
            .spawn(move || run(w))
            .expect("spawn the script watchdog");
        w
    })
}

/// Adds a guard to the watched set. Called once per script.
pub fn register(guard: &Arc<Guard>) {
    let w = watch();
    w.list
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(Arc::downgrade(guard));
    w.cv.notify_one();
}

/// Removes a guard from the watched set. Called once when its script is dropped.
pub fn unregister(guard: &Guard) {
    let w = watch();
    let mut list = w.list.lock().unwrap_or_else(|e| e.into_inner());
    list.retain(|g| !std::ptr::eq(g.as_ptr(), guard));
    w.cv.notify_one();
}

/// Arms `guard` for a call of `lua` on this thread that may run for `after`. Writes the
/// script's state only.
#[inline]
pub fn arm(guard: &Guard, lua: *mut lua_State, after: Duration) {
    let clock = thread_clock();
    let began = clock.filter(|_| !LAZY).and_then(cpu_time);
    let mut s = guard.lock();
    s.lua = lua as usize;
    (s.armed, s.waits, s.deadline) = (true, None, None);
    (s.allowed, s.clock, s.began) = (after, clock, began);
    s.hit = false;
}

/// Disarms `guard` after a call. Returns whether the deadline hook stopped the call.
#[inline]
pub fn disarm(guard: &Guard) -> bool {
    let mut s = guard.lock();
    s.armed = false;
    if s.fire {
        s.unhook();
    }
    std::mem::take(&mut s.hit)
}

/// Stops the count of an armed guard from `now` on, while its script waits for a call into
/// another one. Whether the guard was armed, and [`resume`] is due.
pub fn suspend(guard: &Guard, now: Instant) -> bool {
    let mut s = guard.lock();
    if s.unhook() {
        // Its time is over: it is stopped as soon as it is counted again.
        s.armed = true;
        s.deadline = Some(now);
    }
    if s.armed {
        s.waits = Some(now);
    }
    s.armed
}

/// Counts again for `lua`, without the time since [`suspend`].
pub fn resume(guard: &Guard, lua: *mut lua_State, now: Instant) {
    let mut s = guard.lock();
    s.lua = lua as usize;
    let Some(since) = s.waits.take() else { return };
    let waited = now.saturating_duration_since(since);
    s.deadline = s.deadline.map(|d| d + waited);
    s.began = s.began.map(|b| b + waited);
}

/// Sets the deadline hook on every guard whose armed deadline has passed.
fn fire_due(guard: &Guard, now: Instant) {
    let mut s = guard.lock();
    if !s.armed || s.waits.is_some() {
        return;
    }
    if s.began.is_none() {
        s.began = s.clock.and_then(cpu_time);
    }
    let allowed = s.allowed;
    if *s.deadline.get_or_insert(now + allowed) > now {
        return;
    }
    s.armed = false;
    if s.lua != 0 {
        s.fire = true;
        // SAFETY: see `unhook`; the state is open while `lua` is set.
        unsafe {
            lua_sethook(
                s.lua as *mut lua_State,
                Some(deadline_hook),
                LUA_MASKCOUNT,
                1,
            )
        };
    }
}

fn run(w: &'static Watch) {
    let mut list = w.list.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        list.retain(|g| g.strong_count() > 0);
        if list.is_empty() {
            list = w.cv.wait(list).unwrap_or_else(|e| e.into_inner());
            continue;
        }
        let now = Instant::now();
        let mut tick = Duration::MAX;
        for guard in list.iter().filter_map(Weak::upgrade) {
            fire_due(&guard, now);
            tick = tick.min(guard.tick);
        }
        list =
            w.cv.wait_timeout(list, tick)
                .unwrap_or_else(|e| e.into_inner())
                .0;
    }
}

/// The hook the watchdog sets. It raises the deadline error, or clears itself when the call
/// has time left. Every Rust value it holds is dropped before `lua_error`, which unwinds through Lua.
unsafe extern "C-unwind" fn deadline_hook(l: *mut lua_State, _ar: *mut lua_Debug) {
    let fired = {
        let p = guard_ptr(l);
        if p.is_null() {
            false
        } else {
            // SAFETY: the registry entry is the `Guard` of the script that owns `l`,
            // and the script outlives its state.
            let guard = &*p;
            let mut s = guard.lock();
            let rest = if s.hit { None } else { s.rest() };
            if let (true, Some(rest)) = (s.fire, rest) {
                s.deadline = Some(Instant::now() + rest);
                s.armed = true;
                s.fire = false;
                lua_sethook(l, None, 0, 0);
            }
            s.hit |= s.fire;
            s.fire
        }
    };
    if fired {
        let msg = "cpu deadline exceeded";
        lua_pushlstring(l, msg.as_ptr() as *const c_char, msg.len());
        lua_error(l);
    }
}

/// The `Guard` the script stored in the registry under `gs_guard`, or null.
unsafe fn guard_ptr(l: *mut lua_State) -> *const Guard {
    lua_getfield(l, LUA_REGISTRYINDEX, c"gs_guard".as_ptr());
    let p = lua_touserdata(l, -1) as *const Guard;
    lua_settop(l, -2);
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::*;
    use std::ffi::{c_char, c_int, c_void};

    const DEADLINE: Duration = Duration::from_millis(30);

    /// Keeps the thread off the CPU for twice the deadline.
    unsafe extern "C-unwind" fn stall(_lua: *mut lua_State) -> lua_Ret {
        std::thread::sleep(2 * DEADLINE);
        0
    }

    /// Runs a script under the deadline. Returns its status, and whether it was stopped.
    fn run(script: &str, jit: bool) -> (c_int, bool) {
        let guard = Arc::new(Guard::new(Duration::from_millis(5)));
        register(&guard);
        // SAFETY: the state is made, used and closed here. The guard outlives it.
        let result = unsafe {
            let lua = luaL_newstate();
            lua_pushlightuserdata(lua, Arc::as_ptr(&guard) as *mut c_void);
            lua_setfield(lua, LUA_REGISTRYINDEX, c"gs_guard".as_ptr());
            for (open, name) in [(luaopen_base as lua_CFunction, c""), (luaopen_jit, c"jit")] {
                lua_pushcfunction(lua, open);
                lua_pushlstring(lua, name.as_ptr(), name.count_bytes());
                lua_call(lua, 1, 0);
            }
            lua_pushcfunction(lua, stall);
            lua_setglobal(lua, c"stall".as_ptr());
            if !jit {
                luaJIT_setmode(lua, 0, LUAJIT_MODE_ENGINE | LUAJIT_MODE_OFF);
            }
            let text = script.as_ptr() as *const c_char;
            let loaded = luaL_loadbufferx(lua, text, script.len(), c"test".as_ptr(), c"t".as_ptr());
            assert_eq!(loaded, 0, "{script}");
            arm(&guard, lua, DEADLINE);
            let status = lua_pcall(lua, 0, 0, 0);
            let hit = disarm(&guard);
            unregister(&guard);
            guard.close();
            lua_close(lua);
            (status, hit)
        };
        result
    }

    #[test]
    fn a_script_cannot_catch_the_deadline() {
        let loops = [
            "while true do end",
            "local function spin() while true do end end while true do pcall(spin) end",
            "local function spin() while true do end end
            while true do coroutine.wrap(function() pcall(spin) end)() end",
            "local n = 0 while true do pcall(function() n = n + 1 end) end",
        ];
        for script in loops {
            for jit in [true, false] {
                assert_eq!(run(script, jit), (LUA_ERRRUN, true), "{script}, {jit}");
            }
        }
    }

    #[test]
    fn a_runaway_call_gets_its_whole_deadline_of_thread_time() {
        if cfg!(windows) && thread_clock().is_none() {
            eprintln!("skipped: this system does not count the cycles of a thread");
            return;
        }
        let clock = thread_clock().expect("a thread clock");
        for jit in [true, false] {
            let before = cpu_time(clock).expect("the time");
            assert_eq!(run("while true do end", jit), (LUA_ERRRUN, true));
            let used = cpu_time(clock).expect("the time") - before;
            assert!(used >= DEADLINE, "stopped after {used:?}");
        }
    }

    #[test]
    fn time_that_the_thread_did_not_run_does_not_count() {
        if cfg!(windows) && thread_clock().is_none() {
            eprintln!("skipped: this system does not count the cycles of a thread");
            return;
        }
        for jit in [true, false] {
            let script = "stall() for i = 1, 1e5 do end stall()";
            assert_eq!(run(script, jit), (0, false));
            let script = "stall() while true do end";
            assert_eq!(run(script, jit), (LUA_ERRRUN, true));
        }
    }

    /// Runs `body` with a state and its guard.
    fn with_guard(body: impl FnOnce(&Guard, *mut lua_State)) {
        let guard = Arc::new(Guard::new(Duration::from_millis(5)));
        register(&guard);
        // SAFETY: the state is made, used and closed here.
        unsafe {
            let lua = luaL_newstate();
            body(&guard, lua);
            unregister(&guard);
            guard.close();
            lua_close(lua);
        }
    }

    #[test]
    fn a_suspended_deadline_does_not_run_and_keeps_its_hit() {
        with_guard(|guard, lua| {
            assert!(!suspend(guard, Instant::now()), "not armed");
            arm(guard, lua, DEADLINE);
            // Long enough that the watchdog has seen the call.
            std::thread::sleep(DEADLINE / 2);
            assert!(suspend(guard, Instant::now()));
            std::thread::sleep(2 * DEADLINE);
            resume(guard, lua, Instant::now());
            assert!(!guard.lock().fire, "the wait did not count");
            assert!(!disarm(guard));
            // A call whose time was over is stopped after the wait too.
            arm(guard, lua, Duration::ZERO);
            std::thread::sleep(DEADLINE);
            assert!(guard.lock().fire);
            assert!(suspend(guard, Instant::now()));
            assert!(!guard.lock().fire);
            resume(guard, lua, Instant::now());
            std::thread::sleep(DEADLINE);
            assert!(guard.lock().fire);
            guard.lock().hit = true;
            assert!(suspend(guard, Instant::now()));
            resume(guard, lua, Instant::now());
            assert!(disarm(guard), "a call that had hit stays hit");
        });
    }

    #[test]
    fn many_short_waits_do_not_hide_a_call() {
        with_guard(|guard, lua| {
            arm(guard, lua, DEADLINE);
            let began = Instant::now();
            while !guard.lock().fire {
                assert!(began.elapsed() < 20 * DEADLINE, "the call is never stopped");
                assert!(suspend(guard, Instant::now()));
                resume(guard, lua, Instant::now());
                std::hint::black_box((0..2000).fold(0u64, |a, i| std::hint::black_box(a ^ i)));
            }
            disarm(guard);
        });
    }
}
