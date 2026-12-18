#pragma once
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>

typedef struct UiHost UiHost;
UiHost *ui_open(const char *directory, const char *app, const char *target, uint64_t focus);
// One blocking reader. Release each returned UTF-8 frame with ui_release.
char *ui_next(const UiHost *host);
void ui_release(char *frame);
bool ui_event(const UiHost *host, const unsigned char *bytes, size_t length);
void ui_stop(const UiHost *host);
// Call once after the reader and any concurrent event sends have returned.
void ui_close(UiHost *host);
