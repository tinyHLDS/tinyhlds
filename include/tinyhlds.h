/*
 * tinyhlds C ABI. Hand-written (cbindgen is not installed here); the test
 * crates/tinyhlds-ffi/tests/header.rs checks that every #[no_mangle] function in
 * crates/tinyhlds-ffi/src/lib.rs is declared here.
 *
 * Link libtinyhlds_ffi.a (staticlib) or libtinyhlds_ffi.so (cdylib).
 *
 * Config JSON for tinyhlds_start:
 *   {"game": "<abs path to the game folder>", "map": "de_dust2", "port": 27015,
 *    "maxplayers": 32, "cvars": {"name": "value"}}
 *   game and map are required. port defaults to 27015 (0 picks a free port),
 *   maxplayers to 32 (1..32), cvars to {}. Other top-level keys are ignored and
 *   reported to log_cb at level TINYHLDS_LOG_INFO. Cvar values may be strings,
 *   numbers or booleans (true is "1", false is "0").
 *
 * Threads: log_cb and user may be called from the server's threads. Null pointers
 * are checked. A handle is freed by tinyhlds_stop and must not be used after.
 */

#ifndef TINYHLDS_H
#define TINYHLDS_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Return codes of tinyhlds_command. */
#define TINYHLDS_OK 0
/* The command was not sent: its text is not UTF-8. */
#define TINYHLDS_NOT_SUPPORTED 1
/* A required pointer was null. */
#define TINYHLDS_ERR_NULL -1
/* The call panicked inside the library. The handle is still valid. */
#define TINYHLDS_ERR_INTERNAL -2
/* The server has ended, so the command was not run. The handle still needs tinyhlds_stop. */
#define TINYHLDS_ERR_STOPPED -3

/* Levels passed to log_cb. Diagnostics are reported as INFO. */
#define TINYHLDS_LOG_INFO 0
#define TINYHLDS_LOG_ERROR 1

typedef struct TinyHlds TinyHlds;

typedef void (*TinyhldsLogFn)(int32_t level, const char *msg, void *user);

/*
 * Starts a server. Returns null on error, after sending the error text to log_cb
 * at TINYHLDS_LOG_ERROR. config_json is a NUL-terminated UTF-8 string.
 */
TinyHlds *tinyhlds_start(const char *config_json, TinyhldsLogFn log_cb, void *user);

/*
 * Sends a console command line, as if typed on the dedicated server's console
 * (e.g. "sv_gravity 400", "status", "echo hi"). It runs on the server's next tick
 * and its output goes to log_cb at TINYHLDS_LOG_INFO; an unknown command is
 * reported there too, and still returns TINYHLDS_OK. "quit" asks the server to
 * stop at once (the handle still needs tinyhlds_stop). Returns TINYHLDS_OK,
 * TINYHLDS_NOT_SUPPORTED if cmd is not UTF-8, TINYHLDS_ERR_STOPPED if the server
 * has ended, TINYHLDS_ERR_NULL or TINYHLDS_ERR_INTERNAL.
 */
int32_t tinyhlds_command(TinyHlds *h, const char *cmd);

/* Stops the server, waits for its threads and frees the handle. Null is a no-op. */
void tinyhlds_stop(TinyHlds *h);

/* The library version. A static string; do not free it. */
const char *tinyhlds_version(void);

#ifdef __cplusplus
}
#endif

#endif /* TINYHLDS_H */
