/* Smoke test for the C ABI: start a server, let it run for one second, stop it.
 * Built and run by tests/c_smoke.rs. argv[1] is the config JSON.
 * Exit 0 when the server started, reported its version and stopped. */
#define _POSIX_C_SOURCE 200809L

#include <stdio.h>
#include <unistd.h>

#include "tinyhlds.h"

static void on_log(int32_t level, const char *msg, void *user) {
    (void)user;
    fprintf(level == TINYHLDS_LOG_ERROR ? stderr : stdout, "log[%d] %s\n", (int)level, msg);
}

int main(int argc, char **argv) {
    if (argc != 2) {
        fprintf(stderr, "usage: smoke CONFIG_JSON\n");
        return 2;
    }
    printf("version %s\n", tinyhlds_version());
    TinyHlds *h = tinyhlds_start(argv[1], on_log, NULL);
    if (h == NULL) {
        fprintf(stderr, "tinyhlds_start returned null\n");
        return 1;
    }
    sleep(1);
    tinyhlds_stop(h);
    printf("stopped\n");
    return 0;
}
