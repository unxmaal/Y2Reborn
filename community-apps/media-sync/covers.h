/* Covers from a server, loaded beside everything else: a slow server never makes the wheel wait. SPDX-License-Identifier: MIT */
#ifndef COVERS_H
#define COVERS_H
#include "service.h"

/* The middle of the picture `id`, `w` x `h` pixels; NULL while it is not there, or when there is none. Ask again with each drawing:
 * what was asked for last comes first. It is good until the next call. */
const uint32_t *cover_get(y2_program *, const service *, const account *, const char *id, int w, int h);
/* One came since this was asked last: draw again. */
bool cover_came(void);
/* It is being loaded, or waits for it. */
bool cover_waits(const account *, const char *id, int w, int h);
#endif
