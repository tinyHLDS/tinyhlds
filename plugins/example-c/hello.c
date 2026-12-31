/*
 * /hello in C: the C twin of plugins/example-hello. It answers the player with a
 * chat line that counts the player's uses. The count is per player and is cleared
 * at each map start.
 *
 * Build: plugins/example-c/build.sh. Load: tinyhlds --features dynplugins --plugins DIR.
 *
 * Beside the twin's /hello, two commands show the actions and timers of ABI v2:
 * /hellolater greets the whole server every few seconds, /hellostop ends that.
 *
 * Known difference from the Rust twin: the ABI v1 host table has no edict serial,
 * so a count does not reset when an edict is freed and reused within a map.
 */
#include "tinyhlds_plugin.h"

#include <stdio.h>

#define HELLO_MAX_ENTS 1024

static const ThHost *H;
static uint32_t uses[HELLO_MAX_ENTS];

static ThStatus on_hello(void *user, ThEng *eng, uint16_t ent, ThStr args) {
    ThStatus done = {TH_SUPERCEDE, {true, 0}};
    char text[96];
    int n;
    (void)user;
    (void)args;
    if (ent >= HELLO_MAX_ENTS) {
        return done;
    }
    uses[ent] += 1;
    n = snprintf(text, sizeof text, "hello, that is your %u use of /hello this map",
                 (unsigned)uses[ent]);
    if (n > 0 && (size_t)n < sizeof text) {
        H->say(eng, ent, (ThStr){(const uint8_t *)text, (size_t)n});
    }
    return done;
}

#define STR(text) ((ThStr){(const uint8_t *)(text), sizeof(text) - 1})
#define LATER_SECONDS 5.0f

static uint32_t later_timer;

static void on_later(void *user, ThEng *eng) {
    ThArg text = {TH_ARG_TEXT, 0, 0, {0, 0, 0}, STR("hello again")};
    uint8_t why[128];
    ThBuf error = {why, sizeof why, 0};
    (void)user;
    if (H->action(eng, STR("chat_all"), &text, 1, NULL, &error) != TH_OK) {
        size_t len = error.len < sizeof why ? error.len : sizeof why;
        H->log(eng, (ThStr){why, len});
    }
}

static ThStatus on_hello_later(void *user, ThEng *eng, uint16_t ent, ThStr args) {
    ThStatus done = {TH_SUPERCEDE, {true, 0}};
    (void)user;
    (void)eng;
    (void)ent;
    (void)args;
    if (later_timer == 0 &&
        H->timer_start(LATER_SECONDS, 1, (void *)on_later, NULL, &later_timer, NULL) != TH_OK) {
        later_timer = 0;
    }
    return done;
}

static ThStatus on_hello_stop(void *user, ThEng *eng, uint16_t ent, ThStr args) {
    ThStatus done = {TH_SUPERCEDE, {true, 0}};
    (void)user;
    (void)eng;
    (void)ent;
    (void)args;
    if (later_timer != 0) {
        H->timer_cancel(later_timer);
        later_timer = 0;
    }
    return done;
}

static void on_map_start(void *user, ThEng *eng) {
    (void)user;
    (void)eng;
    for (size_t i = 0; i < HELLO_MAX_ENTS; i++) {
        uses[i] = 0;
    }
}

static int32_t on_load(void *user, ThRegistrar *reg) {
    (void)user;
    later_timer = 0;
    if (H->command(reg, STR("hello"), (void *)on_hello, NULL) != TH_OK ||
        H->command(reg, STR("hellolater"), (void *)on_hello_later, NULL) != TH_OK) {
        return TH_ERR;
    }
    return H->command(reg, STR("hellostop"), (void *)on_hello_stop, NULL);
}

int32_t th_plugin_entry(uint32_t abi, const ThHost *host, ThPlugin *out) {
    static const char pname[] = "example-c";
    static const char pversion[] = "0.1.0";
    static const char pauthor[] = "tinyhlds";
    if (abi != TH_ABI_VERSION) {
        return TH_ERR_ABI;
    }
    H = host;
    out->size = (uint32_t)sizeof(ThPlugin);
    out->abi = TH_ABI_VERSION;
    out->name = (ThStr){(const uint8_t *)pname, sizeof pname - 1};
    out->version = (ThStr){(const uint8_t *)pversion, sizeof pversion - 1};
    out->author = (ThStr){(const uint8_t *)pauthor, sizeof pauthor - 1};
    out->user = NULL;
    out->load = on_load;
    out->map_start = on_map_start;
    out->map_end = NULL;
    out->unload = NULL;
    return TH_OK;
}
