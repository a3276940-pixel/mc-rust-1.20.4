// C interface of the Rust static library (crates/ffi). Keep in sync with crates/ffi/src.
#ifndef MCCLIENT_H
#define MCCLIENT_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// ---- Full app on a CAMetalLayer (crates/ffi/src/app.rs) ----

typedef struct McApp McApp;

// Create the app. documents_dir must contain the user's 1.20.4 client jar.
// Returns NULL and writes a human-readable reason into err on failure.
McApp *mcc_app_create(void *metal_layer, uint32_t width, uint32_t height, const char *documents_dir,
                      char *err, size_t err_cap);
void mcc_app_resize(McApp *app, uint32_t width, uint32_t height);
void mcc_app_frame(McApp *app);
// One finger: id stays the same from began to ended. phase: 0 began, 1 moved, 2 ended,
// 3 cancelled. Coordinates in drawable pixels.
void mcc_app_touch(McApp *app, uint64_t id, int32_t phase, float x, float y);
void mcc_app_text(McApp *app, const char *utf8);
// 0 backspace, 1 enter, 2 escape, 3 tab, 4 up, 5 down, 6 left, 7 right
void mcc_app_key(McApp *app, int32_t key);
// Movement key held (down = true) or released: 0 forward, 1 back, 2 left, 3 right, 4 jump,
// 5 sneak, 6 sprint.
void mcc_app_game_key(McApp *app, int32_t key, bool down);
bool mcc_app_wants_keyboard(const McApp *app);
// The user put the on-screen keyboard away: text fields lose focus.
void mcc_app_keyboard_hidden(McApp *app);
// Physical pixels per point, for PojavLauncher's control layout.
void mcc_app_set_ui_scale(McApp *app, float scale);
// Haptic taps requested since the last call: bit 0 light, bit 1 medium.
uint8_t mcc_app_take_haptics(McApp *app);
// Key bindings: 0 inventory, 1 camera type, 2 drop, 3 drop stack, 4 swap hands, 5 pick block.
void mcc_app_action(McApp *app, int32_t action);
// The player list key (Tab) held or released.
void mcc_app_player_list(McApp *app, bool down);
void mcc_app_free(McApp *app);

// ---- Implemented by the shell, called by Rust ----

// Blocking HTTP request from a background thread. headers: "Key: Value
" lines. The body
// (or an error message) is passed to sink, possibly in pieces. Returns the status code, or -1
// if the request failed.
int32_t mcc_shell_http(const char *method, const char *url, const char *headers, const uint8_t *body,
                       size_t body_len, void *ctx, void (*sink)(void *ctx, const uint8_t *data, size_t len));

// ---- Step-1 console API (crates/ffi/src/lib.rs), kept for debugging ----

typedef struct McSession McSession;

int32_t mcc_status(const char *host, uint16_t port, char *buf, size_t cap);
McSession *mcc_session_start(const char *host, uint16_t port, const char *name);
int32_t mcc_session_poll(McSession *s, char *buf, size_t cap);
void mcc_session_free(McSession *s);

#ifdef __cplusplus
}
#endif

#endif
