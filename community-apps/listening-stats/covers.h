/* The covers inside the song files. Unpacking one takes a while, so small copies are kept. SPDX-License-Identifier: MIT */
#ifndef COVERS_H
#define COVERS_H
#include <stdbool.h>
#include <stdint.h>

enum { COVER = 50, COVER_LARGE = 150 };          /* pixels across */

typedef struct { uint64_t song; uint32_t pixels[COVER * COVER]; } small_cover;
typedef struct {
    small_cover *all;                            /* oldest first */
    int count, room;
    bool changed;
    uint64_t large_song;                         /* whose cover is in `large`; 0: nobody's */
    uint32_t large[COVER_LARGE * COVER_LARGE];
} covers;
#endif
