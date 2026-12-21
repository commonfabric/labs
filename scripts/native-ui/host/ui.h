#pragma once
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>

typedef struct UiHost UiHost;
typedef struct UiSession UiSession;
UiSession *ui_session_open(const char *directory);
// Applications opt in by lending a per-installation 32-byte secret during open.
UiSession *ui_session_with_replica(const char *directory, const unsigned char *key, size_t length);
// Erases the current login without opening a lease. Retry only before a new login.
bool ui_erase_local(const char *directory, const unsigned char *key, size_t length);
// Ends a ui_session_with_replica session even on erasure failure. Retry on
// this handle. Peers observe erasure through SQLite. No effect on ui_session_open.
bool ui_session_forget_replica(const UiSession *session);
// Surfaces retain the session. Close each handle once after its last use.
void ui_session_close(UiSession *session);
UiHost *ui_surface_open(const UiSession *session, const char *app, const char *target, uint64_t focus);
// The application chooses the authorized view. Each handle owns one page.
UiHost *ui_web_open(const UiSession *session, const char *address);
// Called only by the application after a native prompt. Never expose to a page.
bool ui_web_decide(const UiHost *host, uint64_t seq, uint64_t id, bool confirmed);
// One blocking reader. Release each returned UTF-8 frame with ui_release.
char *ui_next(const UiHost *host);
void ui_release(char *frame);
bool ui_event(const UiHost *host, const unsigned char *bytes, size_t length);
void ui_stop(const UiHost *host);
// Call once after the reader and any concurrent event sends have returned.
void ui_surface_close(UiHost *host);

// Application-only access. Request bytes are borrowed during open.
// follow-queued samples local status on receive. It never opens an export.
// A single reader releases each reply with ui_release. Cancel from another
// thread to wake it, then close once all calls on the handle have returned.
typedef struct UiFeed UiFeed;
UiFeed *ui_request_open(const UiSession *session, const unsigned char *request, size_t length);
char *ui_receive(const UiFeed *feed);
void ui_cancel(const UiFeed *feed);
void ui_feed_close(UiFeed *feed);
