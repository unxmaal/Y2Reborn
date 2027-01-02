/* A converted video comes in pieces of a few seconds ("moof" with its "mdat"), and each says when it begins. What a box holds
 * is never trusted: all reading goes through inside(). SPDX-License-Identifier: MIT */
#include "mp4.h"
#include <stdlib.h>
#include <string.h>

#define BOX_MAX (8u << 20)           /* a "moov" or "moof" is far smaller */
#define PIECE_MS 12000               /* the last piece is not longer */

typedef struct { const unsigned char *at; size_t size; } part;

static uint64_t number(part p, size_t at, size_t bytes) {
    uint64_t n = 0;
    if (at > p.size || bytes > p.size - at) return 0;
    for (size_t i = 0; i < bytes; i++) n = n << 8 | p.at[at + i];
    return n;
}
/* The next box of this name in `p` from `*from`; `at` is NULL when there is none. */
static part inside(part p, const char *name, size_t *from) {
    while (p.size >= 8 && *from <= p.size - 8) {
        size_t start = *from, size = (size_t)number(p, start, 4);
        if (size < 8 || size > p.size - start) break;
        *from = start + size;
        if (!memcmp(p.at + start + 4, name, 4)) return (part){p.at + start + 8, size - 8};
    }
    return (part){0};
}
static part first(part p, const char *name) { size_t from = 0; return inside(p, name, &from); }

static void reached(mp4_length *m, uint64_t time, uint32_t scale) {
    double ms = scale ? (double)time * 1000 / scale : 0;
    if (ms > m->ms) m->ms = ms;
}
/* Which tracks there are, and how each counts its time. A file that isn't in pieces says here how long it is. */
static void read_tracks(mp4_length *m, part moov) {
    size_t from = 0;
    for (part trak; m->tracks < MP4_TRACKS && (trak = inside(moov, "trak", &from)).at;) {
        part about = first(trak, "tkhd"), media = first(first(trak, "mdia"), "mdhd");
        bool long_one = number(media, 0, 1) == 1;
        uint32_t scale = (uint32_t)number(media, long_one ? 20 : 12, 4);
        m->track[m->tracks].id = (uint32_t)number(about, number(about, 0, 1) == 1 ? 20 : 12, 4);
        m->track[m->tracks++].scale = scale;
        uint64_t time = long_one ? number(media, 24, 8) : number(media, 16, 4);
        if (time != (long_one ? UINT64_MAX : UINT32_MAX)) reached(m, time, scale);
    }
}
static void read_piece(mp4_length *m, part moof) {
    size_t from = 0;
    for (part traf; (traf = inside(moof, "traf", &from)).at;) {
        uint32_t id = (uint32_t)number(first(traf, "tfhd"), 4, 4);
        part time = first(traf, "tfdt");
        for (int i = 0; i < m->tracks; i++)
            if (m->track[i].id == id) reached(m, number(time, 4, number(time, 0, 1) == 1 ? 8 : 4), m->track[i].scale);
    }
}

static void begin_box(mp4_length *m) {
    part head = {m->head, m->have};
    uint64_t size = number(head, 0, 4);
    bool moov = !memcmp(m->head + 4, "moov", 4), wanted = moov || !memcmp(m->head + 4, "moof", 4);
    if (size == 1) size = number(head, 8, 8);
    if (size < m->have || (wanted && size > BOX_MAX)) { m->damaged = true; return; }
    m->skip = size - m->have;
    m->have = 0;
    if (!wanted || !m->skip) return;
    m->box = malloc(4 + (size_t)m->skip);
    if (!m->box) { m->damaged = true; return; }
    memcpy(m->box, m->head + 4, 4);      /* its name, for the end */
    m->size = (size_t)m->skip; m->filled = 0;
}
static void end_box(mp4_length *m) {
    part all = {m->box + 4, m->size};
    if (!memcmp(m->box, "moov", 4)) read_tracks(m, all); else read_piece(m, all);
    mp4_free(m);
}
void mp4_take(mp4_length *m, const char *data, size_t size) {
    while (size && !m->damaged) {
        if (m->skip) {
            size_t step = m->skip < size ? (size_t)m->skip : size;
            if (m->box) { memcpy(m->box + 4 + m->filled, data, step); m->filled += step; }
            data += step; size -= step; m->skip -= step;
            if (m->box && !m->skip) end_box(m);
            continue;
        }
        m->head[m->have++] = (unsigned char)*data++; size--;
        bool large = m->have >= 4 && !memcmp(m->head, "\0\0\0\1", 4);
        if (m->have == (large ? 16 : 8)) begin_box(m);
    }
}
bool mp4_whole(mp4_length *m, double ms) {
    bool whole = !m->damaged && !m->skip && !m->have && m->ms + PIECE_MS >= ms * 0.98;
    mp4_free(m);
    return whole;
}
void mp4_free(mp4_length *m) { free(m->box); m->box = NULL; }
