/* Covers, made small once and kept. SPDX-License-Identifier: MIT */
#include "app.h"
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

enum { PLACES = 256 };               /* files for covers, so that many books don't fill the player */

static uint32_t hash_of(const char *text) {
    uint32_t hash = 2166136261u;
    for (; *text; text++) hash = (hash ^ (unsigned char)*text) * 16777619u;
    return hash;
}
static void name_of(const record *r, char name[20]) { snprintf(name, 20, "cover-%u", hash_of(r->path) % PLACES); }

/* A file: "W H PATH\n", then three bytes for each pixel. */
bool cover_kept(shelf *s, int which, cover *c) {
    char name[20], path[512];
    size_t size;
    int w = 0, h = 0, head = 0;
    name_of(&s->all[which], name);
    *c = (cover){0};
    char *data = y2_load(s->p, name, &size);
    bool good = data && sscanf(data, "%d %d %511[^\n]%n", &w, &h, path, &head) == 3 && !strcmp(path, s->all[which].path) &&
        w >= 0 && w <= COVER_W && h >= 0 && h <= COVER_H && size == (size_t)head + 1 + (size_t)(w * h * 3);
    if (good && w && h) {
        const unsigned char *from = (const unsigned char *)data + head + 1;
        *c = (cover){w, h, must(malloc((size_t)(w * h) * sizeof(uint32_t)))};
        for (int i = 0; i < w * h; i++, from += 3) c->pixels[i] = 0xFF000000u | (uint32_t)from[0] << 16 | (uint32_t)from[1] << 8 | from[2];
    }
    free(data);
    return good;
}
void cover_look(shelf *s, int which, book *opened) {
    const record *r = &s->all[which];
    const char *problem;
    size_t size = 0;
    int w = 0, h = 0;
    book *b = opened ? opened : book_open(s->p, r->path, &problem);
    char *data = b ? b->format->cover(b, &size) : NULL, name[20];
    uint32_t *pixels = NULL;
    if (data && picture_size(data, size, &w, &h)) {
        float scale = fminf((float)COVER_W / (float)w, (float)COVER_H / (float)h);
        w = (int)fmaxf(1, (float)w * scale);
        h = (int)fmaxf(1, (float)h * scale);
        pixels = picture_fitted(data, size, w, h, false);
    }
    free(data);
    if (!opened) book_close(b);
    if (!pixels) w = h = 0;
    char *file = must(malloc(sizeof(r->path) + 40 + (size_t)(w * h * 3)));
    size_t used = (size_t)sprintf(file, "%d %d %s\n", w, h, r->path);
    for (int i = 0; i < w * h; i++) for (int shift = 16; shift >= 0; shift -= 8) file[used++] = (char)(pixels[i] >> shift);
    name_of(r, name);
    if (y2_save(s->p, name, file, used)) perror(name);
    free(file);
    free(pixels);
}
void draw_cover(y2_program *p, const record *r, const cover *c, int x, int y) {
    static const uint32_t colours[] = {0x2B4A7A, 0x6B3F5E, 0x2F5D50, 0x7A4B2B, 0x4A4D7A, 0x5E5A2F};
    if (c->pixels) { y2_round_image(p, x - c->w / 2, y + (COVER_H - c->h) / 2, c->w, c->h, c->pixels, 6); return; }
    int left = x - COVER_W / 2;
    y2_round(p, left, y, COVER_W, COVER_H, 6, 0xFF000000u | colours[hash_of(r->title) % 6]);
    y2_shade(p, left + 8, y, 1, COVER_H, 0x40000000);
    y2_write_lines(p, left + 16, y + 20, COVER_W - 26, 5, r->title, Y2_S13, 0xFFFFFF, Y2_LEFT);
    y2_write(p, left + 16, y + COVER_H - 26, COVER_W - 26, r->author, Y2_R11, 0xD0D4DC, Y2_LEFT);
}
