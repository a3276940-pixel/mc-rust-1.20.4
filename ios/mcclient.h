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
// phase: 0 began, 1 moved, 2 ended, 3 cancelled. Coordinates in drawable pixels.
void mcc_app_touch(McApp *app, int32_t phase, float x, float y);
void mcc_app_text(McApp *app, const char *utf8);
// 0 backspace, 1 enter, 2 escape, 3 tab, 4 up, 5 down, 6 left, 7 right
void mcc_app_key(McApp *app, int32_t key);
bool mcc_app_wants_keyboard(const McApp *app);
void mcc_app_free(McApp *app);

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
