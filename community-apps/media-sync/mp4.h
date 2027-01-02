/* How far an MP4 goes, seen while it comes: a server that converts doesn't say when its converter stopped early.
 * SPDX-License-Identifier: MIT */
#ifndef MP4_H
#define MP4_H
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define MP4_TRACKS 8
typedef struct {
    unsigned char head[16];
    size_t have;                     /* of `head` */
    uint64_t skip;                   /* bytes up to the next box */
    unsigned char *box;              /* one that is read, or NULL */
    size_t size, filled;             /* of `box` */
    struct { uint32_t id, scale; } track[MP4_TRACKS];
    int tracks;
    double ms;                       /* where its last piece begins */
    bool damaged;
} mp4_length;                        /* starts as {0} */
void mp4_take(mp4_length *, const char *data, size_t size);
/* Ended after a whole box, and plays for about `ms`. Ends the counting. */
bool mp4_whole(mp4_length *, double ms);
void mp4_free(mp4_length *);
#endif
