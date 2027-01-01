/* How long an MP3 plays, counted while it comes: a server that converts doesn't say when its converter stopped early.
 * SPDX-License-Identifier: MIT */
#ifndef MP3_H
#define MP3_H
#include <stddef.h>
#include <stdint.h>

typedef struct {
    unsigned char head[10];
    size_t have;                     /* of `head` */
    size_t skip;                     /* bytes up to the next frame */
    double ms;
} mp3_length;                        /* starts as {0} */
void mp3_take(mp3_length *, const char *data, size_t size);
#endif
