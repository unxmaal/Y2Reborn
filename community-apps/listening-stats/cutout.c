/* SPDX-License-Identifier: MIT */
#include "cutout.h"
#include <ctype.h>
#include <math.h>
#include <stdlib.h>
#include <string.h>

#define PAPER 0xf5f1e6
#define INK 0x0c0b0d
#define RED 0xe60012
#define YELLOW 0xffd400
#define TAPE 0xe8cf9a
enum { LINE = 42, LINE_LARGE = 68 };                              /* of the font; its capitals are 0.57 as high */
enum { TEXT_MOST = 64 };
enum { TALL = 34, WIDE_MOST = 48, GAP = 1, SPACE = 9 };

static char *font_file;
static y2_font *fonts[2];                                         /* for Y2_NORMAL and Y2_LARGE */

void cutout_open(void) {
    size_t size;
    font_file = y2_asset("Anton-Regular.ttf", &size);
    if (!font_file) return;
    fonts[0] = y2_font_open(font_file, size, LINE);
    fonts[1] = y2_font_open(font_file, size, LINE_LARGE);
}
void cutout_close(void) {
    for (int i = 0; i < 2; i++) { y2_font_close(fonts[i]); fonts[i] = NULL; }
    free(font_file);
    font_file = NULL;
}

/* ---- Turned pictures ---- */

static uint32_t mix(uint32_t under, uint32_t over, float part) {
    uint32_t out = 0;
    for (int shift = 0; shift < 24; shift += 8) {
        float a = (float)(under >> shift & 255), b = (float)(over >> shift & 255);
        out |= (uint32_t)(a + (b - a) * part + 0.5f) << shift;
    }
    return out;
}

/* The colour between four pixels. */
static uint32_t between(const uint32_t *pixels, int w, int h, float x, float y) {
    x = fminf(fmaxf(x - 0.5f, 0), (float)(w - 1));
    y = fminf(fmaxf(y - 0.5f, 0), (float)(h - 1));
    int left = (int)x, top = (int)y, right = left + 1 < w ? left + 1 : left, bottom = top + 1 < h ? top + 1 : top;
    uint32_t above = mix(pixels[top * w + left], pixels[top * w + right], x - (float)left);
    uint32_t below = mix(pixels[bottom * w + left], pixels[bottom * w + right], x - (float)left);
    return mix(above, below, y - (float)top);
}

/* A picture around a middle, turned by `angle` (1 is 57 degrees), with smooth edges. */
static void turned(y2_program *p, float cx, float cy, float angle, float scale, const uint32_t *pixels, int w, int h) {
    uint32_t *screen = y2_pixels(p);
    float across = cosf(angle) / scale, down = sinf(angle) / scale, reach = hypotf((float)w, (float)h) * scale / 2 + 1;
    for (int y = (int)fmaxf(cy - reach, 0); y < y2_height(p) && (float)y < cy + reach; y++) {
        for (int x = (int)fmaxf(cx - reach, 0); x < y2_width(p) && (float)x < cx + reach; x++) {
            float dx = (float)x + 0.5f - cx, dy = (float)y + 0.5f - cy;
            float u = dx * across + dy * down + (float)w / 2, v = dy * across - dx * down + (float)h / 2;
            float inside = fminf(fminf(u, (float)w - u), fminf(v, (float)h - v)) * scale + 0.5f;
            uint32_t *to = &screen[y * y2_width(p) + x];
            if (inside > 0) *to = mix(*to, between(pixels, w, h, u, v), fminf(inside, 1));
        }
    }
}

/* Copy a part of the page out, or back in. */
static void copy(y2_program *p, int x, int y, int w, int h, uint32_t *kept, bool back) {
    for (int row = 0; row < h; row++) {
        uint32_t *line = y2_pixels(p) + (y + row) * y2_width(p) + x, *mine = kept + row * w;
        if (back) memcpy(line, mine, (size_t)w * sizeof(*line)); else memcpy(mine, line, (size_t)w * sizeof(*line));
    }
}

/* ---- Letters ---- */

static int wide_of(char letter) {
    int wide = y2_font_width(fonts[0], (char[]){letter, 0}) + 8;
    return wide < WIDE_MOST ? wide : WIDE_MOST;
}

/* It is written straight into the corner of the page, taken from there and put in its place turned. */
static void piece(y2_program *p, float cx, float cy, float angle, float scale, char letter, uint32_t paper, uint32_t ink) {
    uint32_t below[WIDE_MOST * TALL], tile[WIDE_MOST * TALL];
    int wide = wide_of(letter);
    copy(p, 0, 0, wide, TALL, below, false);
    y2_fill(p, 0, 0, wide, TALL, paper == INK ? PAPER : paper);
    if (paper == INK) y2_fill(p, 2, 2, wide - 4, TALL - 4, INK);   /* black needs a border on a black page */
    y2_font_text(p, fonts[0], 4, (TALL - LINE) / 2, (char[]){letter, 0}, ink);
    copy(p, 0, 0, wide, TALL, tile, false);
    copy(p, 0, 0, wide, TALL, below, true);
    turned(p, cx, cy, angle, scale, tile, wide, TALL);
}

/* How wide the title is, or 0 when it can't be cut out. */
static int title_width(const char *text) {
    int width = 0;
    if (!fonts[0]) return 0;
    for (; *text; text++) {
        if (!isascii((unsigned char)*text) || !isprint((unsigned char)*text)) return 0;
        width += *text == ' ' ? SPACE : wide_of((char)toupper((unsigned char)*text)) + GAP;
    }
    return width;
}

bool cutout_title(y2_program *p, int x, int y, const char *text, int width) {
    static const struct { uint32_t paper, ink; } papers[] = {{PAPER, INK}, {RED, PAPER}, {INK, PAPER}, {PAPER, INK}, {YELLOW, INK}};
    static const float angles[] = {-0.05f, 0.03f, 0.07f, -0.03f, 0.05f, -0.07f, 0.02f};
    int natural = title_width(text), count = 0;
    float scale = natural > width ? (float)width / (float)natural : 1, at = (float)x;
    if (!natural || scale < 0.7f) return false;
    for (; *text; text++) {
        if (*text == ' ') { at += SPACE * scale; continue; }
        char letter = (char)toupper((unsigned char)*text);
        float wide = (float)wide_of(letter) * scale, lift = count % 2 ? 1.5f : -1;
        piece(p, at + wide / 2, (float)y + TALL / 2.0f + lift, angles[count % 7], scale, letter,
              papers[count % 5].paper, papers[count % 5].ink);
        at += wide + GAP * scale;
        count++;
    }
    return true;
}

bool cutout_has(const char *text, int width) {
    for (const char *at = text; *at; at++) if ((unsigned char)*at > 0xc5) return false;      /* the font ends with Latin letters */
    return fonts[0] && strlen(text) < TEXT_MOST && y2_font_width(fonts[0], text) * 11 / 10 <= width;                     /* capitals are wider */
}

int cutout_text(y2_program *p, int x, int y, const char *text, uint32_t colour, y2_size size) {
    y2_font *font = fonts[size == Y2_LARGE];
    char capitals[TEXT_MOST];
    size_t length = strlen(text);
    if (!font || length >= sizeof(capitals)) return y2_text_sized(p, x, y, text, colour, size);
    for (size_t i = 0; i <= length; i++) {
        unsigned char c = (unsigned char)text[i];
        bool accent = i && (unsigned char)text[i - 1] == 0xc3 && c >= 0xa0 && c <= 0xbe && c != 0xb7;     /* à to þ, without ÷ */
        capitals[i] = (char)(accent ? c - 0x20 : toupper(c));
    }
    return y2_font_text(p, font, x, y + (y2_line_height(size) - y2_font_height(font)) / 2, capitals, colour);
}

/* ---- Shapes ---- */

void cutout_slab(y2_program *p, int x, int y, int w, int h, uint32_t colour) {
    int lean = h / 5 < w ? h / 5 : 0;
    for (int row = 0; row < h; row++) {
        /* The two ends end inside a pixel: shade that one by its part. */
        float shift = (float)(lean * (h - row)) / (float)h;
        int whole = (int)shift;
        uint32_t part = (uint32_t)((shift - (float)whole) * 255);
        y2_shade(p, x + whole, y + row, 1, 1, (255 - part) << 24 | colour);
        y2_fill(p, x + whole + 1, y + row, w - lean - 1, 1, colour);
        y2_shade(p, x + whole + w - lean, y + row, 1, 1, part << 24 | colour);
    }
}

void cutout_edge(y2_program *p) {
    static const struct { int down, out; } points[] = {{14, 8}, {9, 2}, {17, 6}, {7, 1}, {12, 9}, {15, 3}, {8, 7}, {11, 2}};
    int y = 0, x = 3;
    for (int i = 0; y < y2_height(p); i = (i + 1) % 8) {
        int to_y = y + points[i].down, to_x = points[i].out;
        for (int row = y; row < to_y && row < y2_height(p); row++)
            y2_fill(p, 0, row, x + (to_x - x) * (row - y) / points[i].down, 1, RED);
        y2_line(p, (float)x, (float)y, (float)to_x, (float)to_y, 2, YELLOW);
        y = to_y;
        x = to_x;
    }
}

void cutout_photo(y2_program *p, int x, int y, int size) {
    enum { BORDER = 9, LIP = 22, TAPE_WIDE = 54, TAPE_TALL = 16 };
    int w = size + 2 * BORDER, h = size + BORDER + LIP;
    uint32_t tape[TAPE_WIDE * TAPE_TALL], *photo = malloc((size_t)w * (size_t)h * sizeof(*photo));
    float scale = 0.84f, cx = (float)x + (float)size / 2, cy = (float)y + (float)size / 2;
    if (!photo) return;                                           /* the plain picture stays */
    for (int i = 0; i < w * h; i++) photo[i] = PAPER;
    for (int i = 0; i < TAPE_WIDE * TAPE_TALL; i++) tape[i] = TAPE;
    for (int row = 0; row < size; row++)
        memcpy(photo + (BORDER + row) * w + BORDER, y2_pixels(p) + (y + row) * y2_width(p) + x, (size_t)size * sizeof(*photo));
    y2_fill(p, x, y, size, size, y2_style.background);
    cutout_slab(p, x - 4, y + size / 4, size + 14, size / 2, RED);
    turned(p, cx, cy, -0.06f, scale, photo, w, h);
    turned(p, cx + 4, cy - (float)h * scale / 2 + 3, 0.09f, 1, tape, TAPE_WIDE, TAPE_TALL);
    free(photo);
}
