//! Loading Steam's library, `steamclient.so` or `steamclient64.dll`, and calling it. The interfaces
//! are C++ classes without a virtual destructor and without overloaded methods, so each method is
//! the entry of its place in the declaration order of the public Steam headers, called with the
//! object as first argument, on both x86-64 ABIs. `CSteamID` is a trivially copied 8 bytes and
//! travels as a `u64`, with one difference: the original ABI of Windows gives a class that a method
//! returns through a pointer, which follows the object.
//!
//! The headers pack the callback structures to 4 bytes on Linux and to 8 on Windows. The
//! message of `Steam_BGetCallback` and every structure that callbacks.rs reads have the same
//! places under both, since `CSteamID` is packed to 1.

#[cfg(any(
    all(target_os = "linux", target_arch = "x86_64", not(target_env = "musl")),
    all(windows, target_arch = "x86_64")
))]
pub(crate) use real::Library;

#[cfg(not(any(
    all(target_os = "linux", target_arch = "x86_64", not(target_env = "musl")),
    all(windows, target_arch = "x86_64")
)))]
pub(crate) use absent::Library;

#[cfg(any(
    all(target_os = "linux", target_arch = "x86_64", not(target_env = "musl")),
    all(windows, target_arch = "x86_64")
))]
mod real {
    #[cfg(unix)]
    use super::unix::{address, load};
    #[cfg(windows)]
    use crate::win::{address, load};
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::path::Path;

    /// The largest callback that is read.
    const CALLBACK_MAX: i32 = 4096;

    type CreateInterface = unsafe extern "C" fn(*const c_char, *mut i32) -> *mut c_void;
    type GetCallback = unsafe extern "C" fn(i32, *mut CallbackMsg) -> bool;
    type FreeCallback = unsafe extern "C" fn(i32) -> bool;

    #[repr(C)]
    struct CallbackMsg {
        user: i32,
        callback: i32,
        param: *const u8,
        len: i32,
    }

    /// A logged-on user of the library and its game server interface. It belongs to the
    /// thread that opened it.
    pub(crate) struct Library {
        client: *mut c_void,
        server: *mut c_void,
        pipe: i32,
        user: i32,
        get: GetCallback,
        free: FreeCallback,
    }

    /// The method at `place` in the table of `object`, as the function type `F`.
    ///
    /// # Safety
    /// `object` must be a live C++ object whose table has a method at `place` with the
    /// signature `F`.
    unsafe fn method<F: Copy>(object: *mut c_void, place: usize) -> F {
        assert_eq!(size_of::<F>(), size_of::<*const c_void>());
        // SAFETY: by the caller, an object starts with the pointer to its table, and the
        // table holds a function pointer at `place`; `F` has the size of one.
        unsafe {
            let table = *object.cast::<*const *const c_void>();
            std::mem::transmute_copy(&*table.add(place))
        }
    }

    /// Calls the method at a place of an object's table.
    macro_rules! call {
        ($object:expr, $place:expr, ($($type:ty),*), $ret:ty $(, $arg:expr)*) => {{
            let object = $object;
            // SAFETY: the object came from the library for an interface version whose
            // declaration has this method, with this signature, at this place.
            unsafe {
                let f: unsafe extern "C" fn(*mut c_void $(, $type)*) -> $ret =
                    method(object, $place);
                f(object $(, $arg)*)
            }
        }};
    }

    /// The symbol `name` of `handle`, as the function type `F`.
    ///
    /// # Safety
    /// `handle` must come from `load`, and the symbol must have the signature `F`.
    unsafe fn symbol<F: Copy>(handle: *mut c_void, name: &CStr) -> Result<F, String> {
        assert_eq!(size_of::<F>(), size_of::<*mut c_void>());
        // SAFETY: `handle` is a live library.
        let address = unsafe { address(handle, name) };
        if address.is_null() {
            return Err(format!(
                "it has no {}",
                gs_proto::text::decode(name.to_bytes())
            ));
        }
        // SAFETY: by the caller, the address is a function of the type `F`.
        Ok(unsafe { std::mem::transmute_copy(&address) })
    }

    fn c(text: &str) -> CString {
        use gs_proto::text::Text as _;

        let mut bytes = text.raw().into_owned();
        bytes.retain(|&byte| byte != 0);
        CString::new(bytes).unwrap_or_default()
    }

    impl Library {
        /// Loads the library at `path` and makes a game server user on `ip`. The library
        /// stays loaded for the life of the process.
        pub(crate) fn open(path: &Path, ip: u32, port: u16) -> Result<Self, String> {
            let handle = load(path)?;
            // SAFETY: these are the exports of the library and their signatures.
            let (create, get, free) = unsafe {
                (
                    symbol::<CreateInterface>(handle, c"CreateInterface")?,
                    symbol::<GetCallback>(handle, c"Steam_BGetCallback")?,
                    symbol::<FreeCallback>(handle, c"Steam_FreeLastCallback")?,
                )
            };
            // SAFETY: a version name that ends in a NUL; the code may be null.
            let client = unsafe { create(c"SteamClient012".as_ptr(), std::ptr::null_mut()) };
            if client.is_null() {
                return Err("it has no SteamClient012".into());
            }
            // ISteamClient::SetLocalIPBinding
            call!(client, 7, (u32, u16), (), ip, port);
            let mut pipe = 0;
            // ISteamClient::CreateLocalUser, k_EAccountTypeGameServer
            let user = call!(client, 3, (*mut i32, i32), i32, &mut pipe, 3);
            if user == 0 || pipe == 0 {
                return Err("it gave no game server user".into());
            }
            // ISteamClient::GetISteamGameServer
            let server = call!(
                client,
                6,
                (i32, i32, *const c_char),
                *mut c_void,
                user,
                pipe,
                c"SteamGameServer011".as_ptr()
            );
            if server.is_null() {
                return Err("it has no SteamGameServer011".into());
            }
            Ok(Self {
                client,
                server,
                pipe,
                user,
                get,
                free,
            })
        }

        pub(crate) fn init(
            &mut self,
            ip: u32,
            game_port: u16,
            flags: u32,
            app: u32,
            version: &str,
        ) -> bool {
            let version = c(version);
            // InitGameServer; the query port 0xFFFF means the game socket answers.
            call!(
                self.server,
                0,
                (u32, u16, u16, u32, u32, *const c_char),
                bool,
                ip,
                game_port,
                0xffff,
                flags,
                app,
                version.as_ptr()
            )
        }

        fn text(&mut self, place: usize, text: &str) {
            let text = c(text);
            call!(self.server, place, (*const c_char), (), text.as_ptr());
        }

        fn flag(&mut self, place: usize, on: bool) {
            call!(self.server, place, (bool), (), on);
        }

        fn number(&mut self, place: usize, n: i32) {
            call!(self.server, place, (i32), (), n);
        }

        pub(crate) fn set_product(&mut self, text: &str) {
            self.text(1, text);
        }
        pub(crate) fn set_description(&mut self, text: &str) {
            self.text(2, text);
        }
        pub(crate) fn set_mod_dir(&mut self, text: &str) {
            self.text(3, text);
        }
        pub(crate) fn set_dedicated(&mut self) {
            self.flag(4, true);
        }
        pub(crate) fn log_on_anonymous(&mut self) {
            call!(self.server, 6, (), ());
        }
        pub(crate) fn log_off(&mut self) {
            call!(self.server, 7, (), ());
        }
        pub(crate) fn logged_on(&mut self) -> bool {
            call!(self.server, 8, (), bool)
        }
        pub(crate) fn secure(&mut self) -> bool {
            call!(self.server, 9, (), bool)
        }
        #[cfg(unix)]
        pub(crate) fn steam_id(&mut self) -> u64 {
            call!(self.server, 10, (), u64)
        }
        #[cfg(windows)]
        pub(crate) fn steam_id(&mut self) -> u64 {
            let mut id = 0u64;
            call!(self.server, 10, (*mut u64), *mut u64, &mut id);
            id
        }
        pub(crate) fn restart_requested(&mut self) -> bool {
            call!(self.server, 11, (), bool)
        }
        pub(crate) fn set_max_players(&mut self, n: i32) {
            self.number(12, n);
        }
        pub(crate) fn set_bot_count(&mut self, n: i32) {
            self.number(13, n);
        }
        pub(crate) fn set_server_name(&mut self, text: &str) {
            self.text(14, text);
        }
        pub(crate) fn set_map_name(&mut self, text: &str) {
            self.text(15, text);
        }
        pub(crate) fn set_password(&mut self, on: bool) {
            self.flag(16, on);
        }
        pub(crate) fn clear_key_values(&mut self) {
            call!(self.server, 19, (), ());
        }
        pub(crate) fn set_key_value(&mut self, key: &str, value: &str) {
            let (key, value) = (c(key), c(value));
            call!(
                self.server,
                20,
                (*const c_char, *const c_char),
                (),
                key.as_ptr(),
                value.as_ptr()
            );
        }
        pub(crate) fn set_tags(&mut self, text: &str) {
            self.text(21, text);
        }
        /// SendUserConnectAndAuthenticate: the player's id when Steam takes the ticket.
        pub(crate) fn authenticate(&mut self, ip: u32, ticket: &[u8]) -> Option<u64> {
            let len = u32::try_from(ticket.len()).ok()?;
            let mut id = 0u64;
            let ok = call!(
                self.server,
                24,
                (u32, *const c_void, u32, *mut u64),
                bool,
                ip,
                ticket.as_ptr().cast(),
                len,
                &mut id
            );
            ok.then_some(id)
        }
        pub(crate) fn disconnect(&mut self, id: u64) {
            call!(self.server, 26, (u64), (), id);
        }
        pub(crate) fn update_user(&mut self, id: u64, name: &str, score: u32) {
            let name = c(name);
            call!(
                self.server,
                27,
                (u64, *const c_char, u32),
                bool,
                id,
                name.as_ptr(),
                score
            );
        }
        pub(crate) fn incoming_packet(&mut self, data: &[u8], ip: u32, port: u16) {
            let Ok(len) = i32::try_from(data.len()) else {
                return;
            };
            call!(
                self.server,
                37,
                (*const c_void, i32, u32, u16),
                bool,
                data.as_ptr().cast(),
                len,
                ip,
                port
            );
        }
        /// The length of the next packet to send, written to `out`, and where it goes.
        pub(crate) fn outgoing_packet(&mut self, out: &mut [u8]) -> Option<(usize, u32, u16)> {
            let room = i32::try_from(out.len()).unwrap_or(i32::MAX);
            let (mut ip, mut port) = (0u32, 0u16);
            let len = call!(
                self.server,
                38,
                (*mut c_void, i32, *mut u32, *mut u16),
                i32,
                out.as_mut_ptr().cast(),
                room,
                &mut ip,
                &mut port
            );
            let len = usize::try_from(len).ok()?;
            (len > 0 && len <= out.len()).then_some((len, ip, port))
        }
        pub(crate) fn heartbeats(&mut self, on: bool) {
            self.flag(39, on);
        }
        pub(crate) fn heartbeat_interval(&mut self, seconds: i32) {
            self.number(40, seconds);
        }

        /// The next callback that waits: its id and a copy of its bytes.
        pub(crate) fn callback(&mut self) -> Option<(i32, Vec<u8>)> {
            let mut message = CallbackMsg {
                user: 0,
                callback: 0,
                param: std::ptr::null(),
                len: 0,
            };
            // SAFETY: our own pipe and a message of the library's layout.
            if !unsafe { (self.get)(self.pipe, &mut message) } {
                return None;
            }
            let data = if message.param.is_null() || !(1..=CALLBACK_MAX).contains(&message.len) {
                Vec::new()
            } else {
                // SAFETY: the library gives `len` bytes at `param`, which live until the
                // callback is freed below.
                unsafe { std::slice::from_raw_parts(message.param, message.len as usize) }.to_vec()
            };
            // SAFETY: frees the callback that was just given for this pipe.
            unsafe { (self.free)(self.pipe) };
            Some((message.callback, data))
        }
    }

    impl Drop for Library {
        fn drop(&mut self) {
            // ISteamClient::ReleaseUser, BReleaseSteamPipe and BShutdownIfAllPipesClosed
            call!(self.client, 4, (i32, i32), (), self.pipe, self.user);
            call!(self.client, 1, (i32), bool, self.pipe);
            call!(self.client, 22, (), bool);
        }
    }
}

#[cfg(all(
    unix,
    target_os = "linux",
    target_arch = "x86_64",
    not(target_env = "musl")
))]
mod unix {
    use std::ffi::{c_void, CStr, CString};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    pub(super) fn load(path: &Path) -> Result<*mut c_void, String> {
        // lossy: an OsStr, all kept
        let name = CString::new(path.as_os_str().as_bytes()).map_err(|_| "a bad path")?;
        // SAFETY: `name` ends in a NUL. Loading runs the library's own start code, which
        // is what the owner asked for by naming it.
        let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if !handle.is_null() {
            return Ok(handle);
        }
        // SAFETY: dlerror gives a NUL-ended text after a failure, or null.
        let why = unsafe {
            let why = libc::dlerror();
            (!why.is_null())
                .then(|| gs_proto::text::decode(CStr::from_ptr(why).to_bytes()).into_owned())
        };
        Err(why.unwrap_or_else(|| "it cannot be loaded".into()))
    }

    /// # Safety
    /// `handle` must come from `load`.
    pub(super) unsafe fn address(handle: *mut c_void, name: &CStr) -> *mut c_void {
        // SAFETY: by the caller, a live library; `name` ends in a NUL.
        unsafe { libc::dlsym(handle, name.as_ptr()) }
    }
}

/// A build that cannot load the library.
#[cfg(not(any(
    all(target_os = "linux", target_arch = "x86_64", not(target_env = "musl")),
    all(windows, target_arch = "x86_64")
)))]
mod absent {
    use std::path::Path;

    pub(crate) enum Library {}

    impl Library {
        pub(crate) fn open(_: &Path, _: u32, _: u16) -> Result<Self, String> {
            Err("this build cannot load libraries".into())
        }
        pub(crate) fn init(&mut self, _: u32, _: u16, _: u32, _: u32, _: &str) -> bool {
            match *self {}
        }
        pub(crate) fn set_product(&mut self, _: &str) {}
        pub(crate) fn set_description(&mut self, _: &str) {}
        pub(crate) fn set_mod_dir(&mut self, _: &str) {}
        pub(crate) fn set_dedicated(&mut self) {}
        pub(crate) fn log_on_anonymous(&mut self) {}
        pub(crate) fn log_off(&mut self) {}
        pub(crate) fn logged_on(&mut self) -> bool {
            match *self {}
        }
        pub(crate) fn secure(&mut self) -> bool {
            match *self {}
        }
        pub(crate) fn steam_id(&mut self) -> u64 {
            match *self {}
        }
        pub(crate) fn restart_requested(&mut self) -> bool {
            match *self {}
        }
        pub(crate) fn set_max_players(&mut self, _: i32) {}
        pub(crate) fn set_bot_count(&mut self, _: i32) {}
        pub(crate) fn set_server_name(&mut self, _: &str) {}
        pub(crate) fn set_map_name(&mut self, _: &str) {}
        pub(crate) fn set_password(&mut self, _: bool) {}
        pub(crate) fn clear_key_values(&mut self) {}
        pub(crate) fn set_key_value(&mut self, _: &str, _: &str) {}
        pub(crate) fn set_tags(&mut self, _: &str) {}
        pub(crate) fn authenticate(&mut self, _: u32, _: &[u8]) -> Option<u64> {
            match *self {}
        }
        pub(crate) fn disconnect(&mut self, _: u64) {}
        pub(crate) fn update_user(&mut self, _: u64, _: &str, _: u32) {}
        pub(crate) fn incoming_packet(&mut self, _: &[u8], _: u32, _: u16) {}
        pub(crate) fn outgoing_packet(&mut self, _: &mut [u8]) -> Option<(usize, u32, u16)> {
            match *self {}
        }
        pub(crate) fn heartbeats(&mut self, _: bool) {}
        pub(crate) fn heartbeat_interval(&mut self, _: i32) {}
        pub(crate) fn callback(&mut self) -> Option<(i32, Vec<u8>)> {
            match *self {}
        }
    }
}
