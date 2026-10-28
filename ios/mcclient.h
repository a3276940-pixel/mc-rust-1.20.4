// C interface of the Rust static library (crates/ffi). Keep in sync with crates/ffi/src/lib.rs.
#ifndef MCCLIENT_H
#define MCCLIENT_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct McSession McSession;

// Server list ping. Writes a summary or error message into buf. 0 = ok, -1 = failed.
int32_t mcc_status(const char *host, uint16_t port, char *buf, size_t cap);

// Start an offline-mode session on a background thread. NULL on invalid arguments.
McSession *mcc_session_start(const char *host, uint16_t port, const char *name);

// Next log line into buf: >0 length, 0 nothing pending, -1 session ended and drained.
int32_t mcc_session_poll(McSession *s, char *buf, size_t cap);

// Disconnect and free. The pointer is invalid afterwards.
void mcc_session_free(McSession *s);

#ifdef __cplusplus
}
#endif

#endif
