#pragma once
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>

typedef struct UiHost UiHost;
typedef struct UiSession UiSession;
UiSession *ui_session_open(const char *directory);
// Surfaces retain the session. Close each handle once after its last use.
void ui_session_close(UiSession *session);
UiHost *ui_surface_open(const UiSession *session, const char *app, const char *target, uint64_t focus);
// One blocking reader. Release each returned UTF-8 frame with ui_release.
char *ui_next(const UiHost *host);
void ui_release(char *frame);
bool ui_event(const UiHost *host, const unsigned char *bytes, size_t length);
void ui_stop(const UiHost *host);
// Call once after the reader and any concurrent event sends have returned.
void ui_surface_close(UiHost *host);
