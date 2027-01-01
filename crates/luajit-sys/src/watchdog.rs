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
//! the watchdog does, the first time it sees the call armed, and counts from there. With no
//! script loaded the thread blocks on the condvar, and only `register` and `unregister` wake
//! it.
//!
//! So a call is stopped within its deadline plus two ticks of the sim thread's time.
//!
//! The sim thread takes no lock and changes no value together with the watchdog, so a call
//! shorter than a tick costs a few plain writes. It only writes which call runs, and how long
//! the calls have waited for others. What the watchdog knows of the call is under a lock,
//! which the sim thread takes once the watchdog has set a hook. The watchdog may be late, and
//! set the hook when its call is over: the hook belongs to the number of one call, and takes
//! itself away when it finds another one.

use std::cell::Cell;
use std::ffi::c_char;
use std::sync::atomic::{
    AtomicBool, AtomicU64, AtomicUsize,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, Weak};
use std::time::{Duration, Instant};

use crate::{
    lua_Debug, lua_State, lua_error, lua_getfield, lua_pushlstring, lua_sethook, lua_settop,
    lua_touserdata, LUA_MASKCOUNT, LUA_REGISTRYINDEX,
};

/// The deadline state of one script. Shared by the script and the watchdog.
pub struct Guard {
    /// The number of the running call, 0 for none. `WAITS` is set in it while the call waits
    /// for one into another script, which does not count. Written by the sim thread alone,
    /// after the four values below it.
    call: AtomicU64,
    /// How long the call may run, in nanoseconds.
    allowed: AtomicU64,
    /// The CPU clock of the thread that runs the call, `NO_CLOCK` for none.
    clock: AtomicUsize,
    /// That clock at the start of the call where the watchdog cannot read it, in nanoseconds,
    /// less `waited` then.
    began: AtomicU64,
    /// The nanoseconds that all calls so far have waited.
    waited: AtomicU64,
    /// The number of the last call.
    last: AtomicU64,
    /// Whether a hook is set. Changed under the lock of `seen`.
    hooked: AtomicBool,
    seen: Mutex<Seen>,
    /// How late the deadline may fire.
    tick: Duration,
}

/// Set in the number of a call that waits.
const WAITS: u64 = 1;
const NO_CLOCK: usize = usize::MAX;

/// What the watchdog knows of the last call it saw.
#[derive(Default)]
struct Seen {
    /// The script's state, 0 when it is closed.
    lua: usize,
    call: u64,
    deadline: Option<Instant>,
    /// The CPU clock where the count starts, and `Guard::waited` then.
    began: Option<Duration>,
    waited: u64,
    /// The call whose hook is set, and whether that raised the deadline error.
    fired: u64,
    hit: bool,
}

impl Seen {
    /// Takes the hook away that the watchdog set.
    fn unhook(&mut self, guard: &Guard) {
        if self.lua != 0 {
            // SAFETY: `close` clears `lua` before the state is closed, and this call runs on
            // the sim thread.
            unsafe { lua_sethook(self.lua as *mut lua_State, None, 0, 0) };
        }
        self.fired = 0;
        guard.hooked.store(false, Relaxed);
    }

    /// The time that the call has waited since the watchdog first saw it.
    fn waits(&self, guard: &Guard) -> Duration {
        Duration::from_nanos(guard.waited.load(Relaxed).wrapping_sub(self.waited))
    }

    /// What the call may still run. None when its time is over.
    fn rest(&self, guard: &Guard) -> Option<Duration> {
        let used = guard.clock().and_then(cpu_time)?.checked_sub(self.began?)?;
        guard
            .allowed()
            .checked_sub(used.saturating_sub(self.waits(guard)))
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
            call: AtomicU64::new(0),
            allowed: AtomicU64::new(0),
            clock: AtomicUsize::new(NO_CLOCK),
            began: AtomicU64::new(0),
            waited: AtomicU64::new(0),
            last: AtomicU64::new(0),
            hooked: AtomicBool::new(false),
            seen: Mutex::default(),
            tick,
        }
    }

    /// Watches the calls of `lua`, the main thread of a state.
    ///
    /// # Safety
    /// [`Guard::close`] comes before the state is closed.
    pub unsafe fn open(&self, lua: *mut lua_State) {
        self.seen().lua = lua as usize;
    }

    /// Forgets the state before it is closed, so a late fire cannot touch it.
    pub fn close(&self) {
        self.call.store(0, Relaxed);
        self.seen().lua = 0;
    }

    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn allowed(&self) -> Duration {
        Duration::from_nanos(self.allowed.load(Relaxed))
    }

    fn clock(&self) -> Option<Clock> {
        Some(self.clock.load(Relaxed))
            .filter(|clock| *clock != NO_CLOCK)
            .map(|clock| clock as Clock)
    }
}

/// [`thread_clock`], which is asked for once.
#[inline]
fn own_clock() -> usize {
    thread_local! {
        static OWN: Cell<Option<usize>> = const { Cell::new(None) };
    }
    OWN.with(|own| match own.get() {
        Some(clock) => clock,
        None => {
            let clock = thread_clock().map_or(NO_CLOCK, |clock| clock as usize);
            own.set(Some(clock));
            clock
        }
    })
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

/// Arms `guard` for a call on this thread that may run for `after`. Writes the script's state
/// only. No call of this guard is armed yet.
#[inline]
pub fn arm(guard: &Guard, after: Duration) {
    let clock = own_clock();
    if !LAZY {
        let began = (clock != NO_CLOCK).then(|| cpu_time(clock as Clock));
        let began = began.flatten().map_or(0, |time| time.as_nanos() as u64);
        let waited = guard.waited.load(Relaxed);
        guard.began.store(began.wrapping_sub(waited), Relaxed);
    }
    guard.clock.store(clock, Relaxed);
    guard.allowed.store(after.as_nanos() as u64, Relaxed);
    let call = guard.last.load(Relaxed) + 2 * WAITS;
    guard.last.store(call, Relaxed);
    guard.call.store(call, Release);
}

/// Disarms `guard` after a call. Returns whether the deadline hook stopped the call.
#[inline]
pub fn disarm(guard: &Guard) -> bool {
    let call = guard.call.load(Relaxed);
    guard.call.store(0, Relaxed);
    guard.hooked.load(Relaxed) && unhook(guard, call)
}

/// Takes the hook away. Returns whether it stopped `call`.
#[cold]
fn unhook(guard: &Guard, call: u64) -> bool {
    let mut seen = guard.seen();
    let hit = seen.hit && seen.fired == call & !WAITS;
    seen.unhook(guard);
    seen.hit = false;
    hit
}

/// Stops the count of an armed guard while its script waits for a call into another one.
/// Whether the guard was armed, and [`resume`] is due. A call whose time is over is stopped
/// as soon as it goes on.
#[inline]
pub fn suspend(guard: &Guard) -> bool {
    let call = guard.call.load(Relaxed);
    if call == 0 || call & WAITS != 0 {
        return false;
    }
    guard.call.store(call | WAITS, Relaxed);
    true
}

/// Counts again, without the nanoseconds `waited` since [`suspend`].
#[inline]
pub fn resume(guard: &Guard, waited: u64) {
    let waits = guard.waited.load(Relaxed);
    guard.waited.store(waits.wrapping_add(waited), Relaxed);
    let call = guard.call.load(Relaxed);
    guard.call.store(call & !WAITS, Release);
}

/// Sets the deadline hook on a guard whose armed deadline has passed.
fn fire_due(guard: &Guard, now: Instant) {
    let call = guard.call.load(Acquire);
    if call == 0 || call & WAITS != 0 {
        return;
    }
    let mut seen = guard.seen();
    if seen.call != call {
        seen.call = call;
        seen.deadline = Some(now + guard.allowed());
        seen.waited = guard.waited.load(Relaxed);
        seen.began = match LAZY {
            true => guard.clock().and_then(cpu_time),
            false => guard
                .clock()
                .map(|_| guard.began.load(Relaxed).wrapping_add(seen.waited))
                .map(Duration::from_nanos),
        };
    }
    // The wait is read after the number of the call, so it is whole. One that has ended since
    // makes this too early for the hook, never too late.
    let due = seen
        .deadline
        .is_some_and(|deadline| deadline + seen.waits(guard) <= now);
    if !due || seen.lua == 0 || seen.fired == call {
        return;
    }
    (seen.fired, seen.hit) = (call, false);
    guard.hooked.store(true, Relaxed);
    // SAFETY: the state is open while `lua` is set, and `close` waits for this lock.
    unsafe {
        lua_sethook(
            seen.lua as *mut lua_State,
            Some(deadline_hook),
            LUA_MASKCOUNT,
            1,
        )
    };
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
        // SAFETY: the registry entry is the `Guard` of the script that owns `l`, and the
        // script outlives its state.
        !p.is_null() && over(&*p)
    };
    if fired {
        let msg = "cpu deadline exceeded";
        lua_pushlstring(l, msg.as_ptr() as *const c_char, msg.len());
        lua_error(l);
    }
}

/// Whether the time of the running call is over. Takes the hook away when it is not, and when
/// the hook was set for another call.
fn over(guard: &Guard) -> bool {
    let mut seen = guard.seen();
    if seen.fired != 0 && seen.fired == guard.call.load(Relaxed) {
        match seen.rest(guard).filter(|_| !seen.hit) {
            // Counted from here on, so what it has waited is in it.
            Some(rest) => {
                let waits = seen.waits(guard);
                seen.deadline = (Instant::now() + rest).checked_sub(waits);
            }
            None => {
                seen.hit = true;
                return true;
            }
        }
    }
    seen.unhook(guard);
    false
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
            guard.open(lua);
            arm(&guard, DEADLINE);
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
    fn with_guard(body: impl FnOnce(&Guard)) {
        let guard = Arc::new(Guard::new(Duration::from_millis(5)));
        register(&guard);
        // SAFETY: the state is made, used and closed here.
        unsafe {
            let lua = luaL_newstate();
            guard.open(lua);
            body(&guard);
            unregister(&guard);
            guard.close();
            lua_close(lua);
        }
    }

    /// Whether the watchdog has set the hook of `guard`.
    fn fired(guard: &Guard) -> bool {
        let call = guard.call.load(Relaxed);
        call != 0 && guard.seen().fired == call
    }

    #[test]
    fn a_suspended_deadline_does_not_run_and_keeps_its_hit() {
        with_guard(|guard| {
            assert!(!suspend(guard), "not armed");
            arm(guard, DEADLINE);
            // Long enough that the watchdog has seen the call.
            std::thread::sleep(DEADLINE / 2);
            assert!(suspend(guard));
            let began = Instant::now();
            std::thread::sleep(2 * DEADLINE);
            resume(guard, began.elapsed().as_nanos() as u64);
            assert!(!fired(guard), "the wait did not count");
            assert!(!disarm(guard));
            // A call whose time was over is stopped after the wait too.
            arm(guard, Duration::ZERO);
            std::thread::sleep(DEADLINE);
            assert!(fired(guard));
            assert!(suspend(guard));
            assert!(!fired(guard));
            resume(guard, 0);
            std::thread::sleep(DEADLINE);
            assert!(fired(guard));
            guard.seen().hit = true;
            assert!(suspend(guard));
            resume(guard, 0);
            assert!(disarm(guard), "a call that had hit stays hit");
        });
    }

    #[test]
    fn many_short_waits_do_not_hide_a_call() {
        with_guard(|guard| {
            arm(guard, DEADLINE);
            let began = Instant::now();
            while !fired(guard) {
                assert!(began.elapsed() < 20 * DEADLINE, "the call is never stopped");
                let wait = Instant::now();
                assert!(suspend(guard));
                resume(guard, wait.elapsed().as_nanos() as u64);
                std::hint::black_box((0..2000).fold(0u64, |a, i| std::hint::black_box(a ^ i)));
            }
            disarm(guard);
        });
    }

    /// Runs `script` in `lua`, whose guard is armed or not. Its status.
    fn go(lua: *mut lua_State, script: &str) -> c_int {
        // SAFETY: the state is open.
        unsafe {
            let text = script.as_ptr() as *const c_char;
            let loaded = luaL_loadbufferx(lua, text, script.len(), c"test".as_ptr(), c"t".as_ptr());
            assert_eq!(loaded, 0, "{script}");
            let status = lua_pcall(lua, 0, 0, 0);
            lua_settop(lua, 0);
            status
        }
    }

    #[test]
    fn a_hook_that_comes_late_does_not_stop_the_next_call() {
        const COUNT: &str = "for i = 1, 1e4 do end";
        with_guard(|guard| {
            let lua = guard.seen().lua as *mut lua_State;
            // SAFETY: the state is open.
            unsafe {
                lua_pushlightuserdata(lua, guard as *const Guard as *mut c_void);
                lua_setfield(lua, LUA_REGISTRYINDEX, c"gs_guard".as_ptr());
            }
            for armed in [true, false] {
                arm(guard, Duration::ZERO);
                std::thread::sleep(DEADLINE);
                assert!(fired(guard));
                // The call ends, but the watchdog sets its hook just after that.
                guard.call.store(0, Relaxed);
                if armed {
                    arm(guard, 100 * DEADLINE);
                }
                assert_eq!(go(lua, COUNT), 0, "{armed}");
                assert!(!guard.hooked.load(Relaxed), "the hook is gone");
                assert!(!disarm(guard));
            }
            // And the calls after it are watched as before.
            arm(guard, DEADLINE);
            assert_eq!(go(lua, "while true do end"), LUA_ERRRUN);
            assert!(disarm(guard));
            assert!(!disarm(guard), "a hit is told once");
        });
    }

    #[test]
    fn a_wait_does_not_count_in_a_call_that_was_seen_before() {
        with_guard(|guard| {
            let lua = guard.seen().lua as *mut lua_State;
            // SAFETY: the state is open.
            unsafe {
                lua_pushlightuserdata(lua, guard as *const Guard as *mut c_void);
                lua_setfield(lua, LUA_REGISTRYINDEX, c"gs_guard".as_ptr());
            }
            arm(guard, 2 * DEADLINE);
            std::thread::sleep(DEADLINE / 2);
            assert!(suspend(guard));
            // Busy, so that the clock of the thread counts it.
            let began = Instant::now();
            while began.elapsed() < 4 * DEADLINE {}
            resume(guard, began.elapsed().as_nanos() as u64);
            assert_eq!(go(lua, "for i = 1, 1e5 do end"), 0);
            assert_eq!(go(lua, "while true do end"), LUA_ERRRUN);
            assert!(disarm(guard));
        });
    }
}
