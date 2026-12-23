// C API of crates/rc-mobile. Strings are UTF-8 and NUL terminated; JSON shapes are in docs/APP_API.md.
// Callbacks run on engine threads; pointers passed to them are valid only during the call.
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct RcSession RcSession;
typedef void (*RcResult)(void *ctx, const char *json);

typedef struct {
  void *ctx;
  void (*event)(void *ctx, const char *json);
  void (*cursor)(void *ctx, float x, float y, bool visible);
  void (*cursor_shape)(void *ctx, uint64_t id, uint16_t hot_x, uint16_t hot_y, const uint8_t *png, size_t len);
  void (*cursor_ref)(void *ctx, uint64_t id);
  // H.264 Annex B, one access unit; key frames start with SPS and PPS.
  void (*video)(void *ctx, const uint8_t *data, size_t len, bool key, uint32_t seq, uint64_t ts_us);
  // Interleaved stereo, 48 kHz; `samples` counts both channels.
  void (*audio)(void *ctx, const float *pcm, size_t samples);
  void (*clipboard_text)(void *ctx, const char *text);
  void (*clipboard_image)(void *ctx, const uint8_t *png, size_t len);
  // The last callback: `ctx` is not used after it.
  void (*released)(void *ctx);
} RcCallbacks;

enum { RC_MOD_CTRL = 1, RC_MOD_ALT = 2, RC_MOD_SHIFT = 4, RC_MOD_META = 8 };
enum { RC_LEFT = 0, RC_RIGHT = 1, RC_MIDDLE = 2, RC_BACK = 3, RC_FORWARD = 4 };

// {"dataDir","deviceName","appVersion"}. True when ready; later calls change nothing.
bool rc_init(const char *config_json);
void rc_string_free(char *s);
// Fingerprint of this phone's key, as hosts show it. Free with rc_string_free.
char *rc_fingerprint(void);
// Fingerprint of the computer's pinned key, or NULL.
char *rc_host_fingerprint(const char *id);
void rc_forget_host(const char *id);

// ids_json: ["123456789"]; relay may be NULL. {"devices":{id:{"online","lastSeen"}}} or {"error"}.
void rc_presence(const char *relay, const char *ids_json, void *ctx, RcResult done);
// {"ok","latency_ms","version","error"}
void rc_check_relay(const char *url, void *ctx, RcResult done);
// macs_json: ["aa:bb:cc:dd:ee:ff"]. {"sent"} or {"error"}.
void rc_wake(const char *macs_json, void *ctx, RcResult done);

// {"deviceId","password","relayUrl","name","quality","maxFps","direct","clipboardSync","reconnect","downloadsDir",
//  "keyboardLayout":"us"|"qwertz"|"azerty"}; only deviceId is required. NULL when the options are invalid
// (then `released` is not called).
RcSession *rc_session_connect(const char *options_json, RcCallbacks callbacks);
// Disconnects. Callbacks may still arrive until `released`.
void rc_session_free(RcSession *s);

// x and y are 0..1 of the shared display.
void rc_session_move(const RcSession *s, float x, float y);
void rc_session_button(const RcSession *s, int32_t button, bool down);
// Pixels; positive dy scrolls the content down.
void rc_session_wheel(const RcSession *s, float dx, float dy);
// `code` is a KeyboardEvent.code.
void rc_session_key(const RcSession *s, const char *code, bool down);
void rc_session_tap_key(const RcSession *s, uint32_t mods, const char *code);
void rc_session_text(const RcSession *s, const char *text);
// Typed characters while modifiers are active.
void rc_session_shortcut(const RcSession *s, uint32_t mods, const char *text);
void rc_session_release_all(const RcSession *s);
bool rc_session_clipboard_text(const RcSession *s, const char *text, bool paste);
bool rc_session_clipboard_image(const RcSession *s, const uint8_t *png, size_t len, bool paste);
// SessionCommand as JSON. False when it isn't one.
bool rc_session_command(const RcSession *s, const char *json);
void rc_session_retry(const RcSession *s, const char *password);
void rc_session_accept_host_key(const RcSession *s);
// Fingerprint of the changed key the computer presented, or NULL.
char *rc_session_offered_fingerprint(const RcSession *s);
// SessionSnapshot as JSON.
char *rc_session_snapshot(const RcSession *s);

#ifdef __cplusplus
}
#endif
