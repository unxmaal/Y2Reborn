/* Letters for reading, drawn by stb_truetype.h (public domain). SPDX-License-Identifier: MIT */
#include "page.h"
#include <math.h>
#include <stdio.h>
#include <stdlib.h>

#define STB_TRUETYPE_IMPLEMENTATION
#define STBTT_STATIC
#pragma GCC diagnostic ignored "-Wunused-function"   /* to the end of the file: GCC tells it there */
#include "stb_truetype.h"

enum { LETTERS = 1024, PAIRS = 96, FACES = 24, UNKNOWN = INT16_MAX };
typedef struct { unsigned key; int w, h, x, y; unsigned char *level; } letter;
struct face {
    const stbtt_fontinfo *font;
    int family, style, height;
    float scale;
    letter kept[LETTERS];            /* key 0: empty */
    int16_t pairs[PAIRS][PAIRS];     /* advances of plain letters before one another */
};

static stbtt_fontinfo fonts[FAMILIES][STYLES];
static face *faces[FACES];
static int face_count;

bool type_open(void) {
    /* Open Sans has no bold italic here: its bold does. */
    static const char *const names[FAMILIES][STYLES] = {
        {"Literata-Regular.ttf", "Literata-Bold.ttf", "Literata-Italic.ttf", "Literata-BoldItalic.ttf"},
        {"OpenSans-Regular.ttf", "OpenSans-SemiBold.ttf", "OpenSans-Italic.ttf", "OpenSans-SemiBold.ttf"}};
    for (int i = 0; i < FAMILIES * STYLES; i++) {
        size_t size;
        unsigned char *data = (unsigned char *)y2_asset(names[i / STYLES][i % STYLES], &size);      /* stays until the app ends */
        if (!data || !stbtt_InitFont(&fonts[i / STYLES][i % STYLES], data, 0)) return false;
    }
    return true;
}
static void face_free(face *f) {
    for (int i = 0; i < LETTERS; i++) stbtt_FreeBitmap(f->kept[i].level, NULL);
    free(f);
}
face *face_of(int family, int style, int height) {
    for (int i = 0; i < face_count; i++) if (faces[i]->family == family && faces[i]->style == style && faces[i]->height == height) return faces[i];
    face *f = must(calloc(1, sizeof(*f)));
    f->font = &fonts[family][style];
    f->family = family; f->style = style; f->height = height;
    f->scale = stbtt_ScaleForMappingEmToPixels(f->font, (float)height);
    for (int i = 0; i < PAIRS * PAIRS; i++) f->pairs[i / PAIRS][i % PAIRS] = UNKNOWN;
    if (face_count == FACES) {       /* many sizes were tried */
        face_free(faces[0]);
        for (int i = 1; i < FACES; i++) faces[i - 1] = faces[i];
        face_count--;
    }
    return faces[face_count++] = f;
}
static int measure(const face *f, unsigned code, unsigned next) {
    int wide, left, glyph = stbtt_FindGlyphIndex(f->font, (int)code);
    stbtt_GetGlyphHMetrics(f->font, glyph, &wide, &left);
    if (next > ' ') wide += stbtt_GetGlyphKernAdvance(f->font, glyph, stbtt_FindGlyphIndex(f->font, (int)next));
    return (int)lroundf((float)wide * f->scale * 64);
}
int advance(face *f, unsigned code, unsigned next) {
    if (code == SOFT_HYPHEN) return 0;
    unsigned a = code - ' ', b = next > ' ' ? next - ' ' : 0;
    if (a >= PAIRS) return measure(f, code, 0);
    int16_t *kept = &f->pairs[a][b < PAIRS ? b : 0];
    if (*kept == UNKNOWN) *kept = (int16_t)measure(f, code, b < PAIRS ? next : 0);
    return *kept;
}
static const letter *find(face *f, unsigned code, unsigned quarter) {
    unsigned key = code << 2 | quarter;
    letter *l = &f->kept[key % LETTERS];
    if (l->key != key) {
        stbtt_FreeBitmap(l->level, NULL);
        *l = (letter){.key = key};
        l->level = stbtt_GetCodepointBitmapSubpixel(f->font, f->scale, f->scale, (float)quarter / 4, 0, (int)code, &l->w, &l->h, &l->x, &l->y);
    }
    return l;
}
static uint32_t mix(uint32_t under, uint32_t over, unsigned level) {
    uint32_t out = 0;
    for (int shift = 0; shift <= 16; shift += 8)
        out |= (((under >> shift & 255) * (255 - level) + (over >> shift & 255) * level) / 255) << shift;
    return out;
}
void draw_letter(y2_program *p, face *f, int x, int base, unsigned code, uint32_t colour) {
    x += 8;                          /* to the nearest quarter */
    const letter *l = find(f, code, (unsigned)(x >> 4 & 3));
    uint32_t *pixels = y2_pixels(p);
    int across = y2_width(p), down = y2_height(p), left = (x >> 6) + l->x;
    for (int row = 0; l->level && row < l->h; row++) {
        int y = base + l->y + row;
        if (y < 0 || y >= down) continue;
        for (int col = left < 0 ? -left : 0; col < l->w && left + col < across; col++) {
            unsigned level = l->level[row * l->w + col];
            uint32_t *to = &pixels[y * across + left + col];
            if (level) *to = mix(*to, colour, level);
        }
    }
}
