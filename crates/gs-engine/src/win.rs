//! The calls of Windows that the engine makes: the socket, the wake of the network thread, the
//! timer, the clocks and the console.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::os::windows::io::AsRawSocket as _;
use std::sync::{Arc, Condvar, Mutex, Once, OnceLock, PoisonError};
use std::time::Duration;

use windows_sys::Win32::Foundation::{FILETIME, HANDLE, INVALID_HANDLE_VALUE, SYSTEMTIME};
use windows_sys::Win32::Media::timeBeginPeriod;
use windows_sys::Win32::Networking::WinSock as ws;
use windows_sys::Win32::System::Console as console;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading as threading;

use crate::net::{RecvBatch, MAX_RECV};
use crate::server_log::LocalTime;

/// The socket's buffers. Windows gives a UDP socket 64 KiB, which a full server fills within
/// one slow frame; Linux gives about 200 KiB.
const SOCKET_BUFFER: i32 = 1 << 20;

/// Switches off the two errors that a datagram to a closed port or an expired one leaves on a
/// later receive (10054 and 10052), and makes the buffers larger.
pub(crate) fn tune_socket(sock: &UdpSocket) -> Vec<String> {
    let raw = sock.as_raw_socket() as ws::SOCKET;
    let mut warnings = Vec::new();
    for (name, code) in [
        ("SIO_UDP_CONNRESET", ws::SIO_UDP_CONNRESET),
        ("SIO_UDP_NETRESET", ws::SIO_UDP_NETRESET),
    ] {
        let off = 0_i32;
        let mut written = 0_u32;
        // SAFETY: `raw` is the open socket that `sock` owns. The call reads the four bytes of
        // `off` and writes `written`, and both outlive it.
        let failed = unsafe {
            ws::WSAIoctl(
                raw,
                code,
                std::ptr::addr_of!(off).cast(),
                4,
                std::ptr::null_mut(),
                0,
                &mut written,
                std::ptr::null_mut(),
                None,
            )
        };
        if failed != 0 {
            warnings.push(format!("WARNING: UDP_OpenSocket: {name}: {}", last_error()));
        }
    }
    for (name, option) in [("SO_RCVBUF", ws::SO_RCVBUF), ("SO_SNDBUF", ws::SO_SNDBUF)] {
        // SAFETY: the call reads the four bytes of the constant, which lives through it.
        let failed = unsafe {
            ws::setsockopt(
                raw,
                ws::SOL_SOCKET,
                option,
                SOCKET_BUFFER.to_ne_bytes().as_ptr(),
                4,
            )
        };
        if failed != 0 {
            warnings.push(format!("WARNING: UDP_OpenSocket: {name}: {}", last_error()));
        }
    }
    warnings
}

fn last_error() -> io::Error {
    // SAFETY: no arguments; it reads this thread's last socket error.
    io::Error::from_raw_os_error(unsafe { ws::WSAGetLastError() })
}

/// Waits up to `timeout_ms` (without end when negative) until one of `socks` can be read.
fn readable<const N: usize>(socks: [&UdpSocket; N], timeout_ms: i32) -> io::Result<[bool; N]> {
    let mut fds = socks.map(|sock| ws::WSAPOLLFD {
        fd: sock.as_raw_socket() as ws::SOCKET,
        events: ws::POLLRDNORM,
        revents: 0,
    });
    // SAFETY: `fds` is an array of N valid entries for the call.
    let ready = unsafe { ws::WSAPoll(fds.as_mut_ptr(), N as u32, timeout_ms) };
    if ready < 0 {
        return Err(last_error());
    }
    Ok(fds.map(|fd| fd.revents != 0))
}

/// One datagram that waits, cut to `MAX_RECV` bytes as Linux cuts it. Windows gives an error
/// and no sender for one that does not fit, so it is read whole here. A blocking socket is not
/// waited for, as with `MSG_DONTWAIT`.
fn take(sock: &UdpSocket, out: &mut [u8]) -> io::Result<Option<(SocketAddrV4, usize)>> {
    let mut whole = [0_u8; 65536];
    loop {
        if !readable([sock], 0)?[0] {
            return Ok(None);
        }
        match sock.recv_from(&mut whole) {
            Ok((len, SocketAddr::V4(from))) => {
                let len = len.min(out.len());
                out[..len].copy_from_slice(&whole[..len]);
                return Ok(Some((from, len)));
            }
            Ok((_, SocketAddr::V6(_))) => {}
            Err(error) => {
                return match (error.kind(), error.raw_os_error()) {
                    (io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted, _) => Ok(None),
                    // Where the ioctl of `tune_socket` did not take.
                    (_, Some(ws::WSAECONNRESET | ws::WSAENETRESET)) => continue,
                    _ => Err(error),
                };
            }
        }
    }
}

/// Waits up to `timeout_ms` for datagrams, then fills `batch` with those that are ready.
pub(crate) fn recv_batch(
    sock: &UdpSocket,
    batch: &mut RecvBatch,
    timeout_ms: i32,
) -> io::Result<usize> {
    batch.count = 0;
    if timeout_ms != 0 && !readable([sock], timeout_ms)?[0] {
        return Ok(0);
    }
    while batch.count < batch.bufs.len() {
        match take(sock, &mut batch.bufs[batch.count]) {
            Ok(Some((from, len))) => {
                batch.addrs[batch.count] = from;
                batch.lens[batch.count] = len;
                batch.count += 1;
            }
            Ok(None) => break,
            Err(error) if batch.count == 0 => return Err(error),
            Err(_) => break,
        }
    }
    Ok(batch.count)
}

/// Takes one queued datagram without waiting.
pub(crate) fn recv_one(
    sock: &UdpSocket,
    buf: &mut [u8; MAX_RECV],
) -> io::Result<Option<(SocketAddrV4, usize)>> {
    take(sock, buf)
}

/// Wakes the network thread, which waits for its socket and for this at once: a UDP socket on
/// the loopback interface that is connected to itself, so that no other sender reaches it.
#[derive(Clone)]
pub struct FrameWake(Arc<UdpSocket>);

impl FrameWake {
    pub fn new() -> io::Result<Self> {
        let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
        sock.connect(sock.local_addr()?)?;
        sock.set_nonblocking(true)?;
        Ok(Self(Arc::new(sock)))
    }

    /// Never blocks: with a full buffer a wake is pending already.
    pub fn notify(&self) {
        let _ = self.0.send(&[0]);
    }

    pub(crate) fn wait(&self, timeout_ms: i32) -> io::Result<bool> {
        Ok(readable([&self.0], timeout_ms)?[0])
    }

    /// Whether the socket, and whether the wake, has something.
    pub(crate) fn wait_with_socket(
        &self,
        sock: &UdpSocket,
        timeout_ms: i32,
    ) -> io::Result<(bool, bool)> {
        let [socket, wake] = readable([sock, &self.0], timeout_ms)?;
        Ok((socket, wake))
    }

    pub(crate) fn drain(&self) {
        let mut byte = [0];
        while self.0.recv(&mut byte).is_ok() {}
    }
}

/// Asks for a timer of 1 ms for the whole run, and keeps Windows 11 from taking it back while
/// the window is hidden. `std::thread::sleep` has a high resolution timer of its own from
/// Windows 10 1803; this is for older ones and for the waits with a time limit.
pub(crate) fn fine_timer() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let state = threading::PROCESS_POWER_THROTTLING_STATE {
            Version: threading::PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: threading::PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
            StateMask: 0,
        };
        // SAFETY: the call reads `state` for the size given. A Windows that does not know the
        // setting fails the call, which changes nothing. timeBeginPeriod takes a number.
        unsafe {
            threading::SetProcessInformation(
                threading::GetCurrentProcess(),
                threading::ProcessPowerThrottling,
                std::ptr::addr_of!(state).cast(),
                std::mem::size_of_val(&state) as u32,
            );
            timeBeginPeriod(1);
        }
    });
}

/// The processor time of this process, in the kernel and out of it.
pub(crate) fn process_cpu_time() -> Duration {
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut ended, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: the four times are writable, and the handle of the own process is always valid.
    let ok = unsafe {
        threading::GetProcessTimes(
            threading::GetCurrentProcess(),
            &mut created,
            &mut ended,
            &mut kernel,
            &mut user,
        )
    };
    if ok == 0 {
        return Duration::ZERO;
    }
    let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    // A FILETIME counts 100 ns.
    Duration::from_nanos((ticks(kernel) + ticks(user)).saturating_mul(100))
}

pub(crate) fn local_time() -> LocalTime {
    // SAFETY: SYSTEMTIME is plain numbers, for which zeros are valid; the call fills it.
    let now = unsafe {
        let mut now: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut now);
        now
    };
    LocalTime {
        year: i32::from(now.wYear),
        mon: u32::from(now.wMonth),
        mday: u32::from(now.wDay),
        hour: u32::from(now.wHour),
        min: u32::from(now.wMinute),
        sec: u32::from(now.wSecond),
    }
}

/// The console's input handle and its mode from before [`no_quick_edit`].
static CONSOLE_MODE: OnceLock<u32> = OnceLock::new();

fn input_handle() -> Option<HANDLE> {
    // SAFETY: takes a number and gives a handle or INVALID_HANDLE_VALUE.
    let handle = unsafe { console::GetStdHandle(console::STD_INPUT_HANDLE) };
    (!handle.is_null() && handle != INVALID_HANDLE_VALUE).then_some(handle)
}

/// Switches off the console's "quick edit": with it, a click in the window selects text, and
/// every write to the window then waits, which stops the server. False without a console.
pub(crate) fn no_quick_edit() -> bool {
    let Some(input) = input_handle() else {
        return false;
    };
    let mut mode = 0;
    // SAFETY: `mode` is writable; the call fails for a handle that is no console.
    if unsafe { console::GetConsoleMode(input, &mut mode) } == 0 {
        return false;
    }
    let saved = *CONSOLE_MODE.get_or_init(|| mode);
    let wanted = (saved | console::ENABLE_EXTENDED_FLAGS) & !console::ENABLE_QUICK_EDIT_MODE;
    // SAFETY: the handle is the console's input, and the call takes a number.
    unsafe { console::SetConsoleMode(input, wanted) != 0 }
}

pub(crate) fn restore_console() {
    if let (Some(&mode), Some(input)) = (CONSOLE_MODE.get(), input_handle()) {
        // SAFETY: as above.
        unsafe { console::SetConsoleMode(input, mode | console::ENABLE_EXTENDED_FLAGS) };
    }
}

/// Set by the first event that asks the program to end.
static STOP: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

/// How long the handler holds a closed window, a logoff or a shutdown open. Windows ends the
/// process when the handler returns, and after about five seconds whatever it does.
const CLOSING: Duration = Duration::from_secs(10);

unsafe extern "system" fn on_console_event(event: u32) -> i32 {
    *STOP.0.lock().unwrap_or_else(PoisonError::into_inner) = true;
    STOP.1.notify_all();
    if !matches!(event, console::CTRL_C_EVENT | console::CTRL_BREAK_EVENT) {
        // The process ends here as soon as the main thread is done.
        std::thread::sleep(CLOSING);
    }
    1
}

/// Takes Ctrl+C, Ctrl+Break, the close of the window, logoff and shutdown from the default,
/// which ends the process at once.
pub(crate) fn hold_console_events() {
    static ONCE: Once = Once::new();
    // SAFETY: the handler lives as long as the program and only touches `STOP`.
    ONCE.call_once(|| unsafe {
        console::SetConsoleCtrlHandler(Some(on_console_event), 1);
    });
}

/// Returns at the first such event.
pub(crate) fn wait_for_console_event() {
    let mut stop = STOP.0.lock().unwrap_or_else(PoisonError::into_inner);
    while !*stop {
        stop = STOP.1.wait(stop).unwrap_or_else(PoisonError::into_inner);
    }
}
