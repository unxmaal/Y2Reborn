/* SPDX-License-Identifier: MIT */
#include "app.h"
#include "cutout.h"
#include <stdio.h>
#include <string.h>

int width_of(const app *a) { return y2_width(a->p) - 2 * EDGE; }

int cut_text(const app *a, int x, int y, const char *text, int width, uint32_t colour, y2_size size) {
    char cut[256];
    if (y2_text_width(text, size) <= width) return y2_text_sized(a->p, x, y, text, colour, size);
    size_t fits = 0, length = strnlen(text, sizeof(cut) - 4);
    memcpy(cut, text, length);
    cut[length] = 0;
    width -= y2_text_width("…", size);
    for (size_t i = 1; i <= length; i++) {
        if ((cut[i] & 0xC0) == 0x80) continue;                    /* inside a character */
        char kept = cut[i];
        cut[i] = 0;
        bool room = y2_text_width(cut, size) <= width;
        cut[i] = kept;
        if (!room) break;
        fits = i;
    }
    while (fits && cut[fits - 1] == ' ') fits--;
    memcpy(cut + fits, "…", sizeof("…"));
    return y2_text_sized(a->p, x, y, cut, colour, size);
}
void right_text(const app *a, int right, int y, const char *text, uint32_t colour, y2_size size) {
    y2_text_sized(a->p, right - y2_text_width(text, size), y, text, colour, size);
}

int strong_text(const app *a, int x, int y, const char *text, uint32_t colour, y2_size size) {
    return look->cut_out ? cutout_text(a->p, x, y, text, colour, size) : y2_text_sized(a->p, x, y, text, colour, size);
}

void draw_chosen(const app *a, int y, int h, uint32_t colour) {
    if (look->cut_out) cutout_slab(a->p, EDGE - 12, y, width_of(a) + 24, h, colour);
    else y2_fill(a->p, EDGE - 10, y, width_of(a) + 20, h, colour);
}

/* The signs are those of the buttons that change it. Where it begins. */
static int draw_period(const app *a, int right) {
    const char *name = periods[a->period].name;
    bool less = a->period > 0, more = a->period + 1 < PERIODS;
    int sign = y2_text_width("▶", Y2_SMALL), wide = y2_text_width(name, Y2_SMALL), x = right - sign - 8 - wide;
    right_text(a, right, 20, "▶", more ? look->strong : look->faint, Y2_SMALL);
    if (look->cut_out) cutout_slab(a->p, x - 5, 18, wide + 10, 24, look->strong);
    y2_text_sized(a->p, x, 20, name, look->cut_out ? y2_style.background : y2_style.text, Y2_SMALL);
    y2_text_sized(a->p, x - 8 - sign, 20, "◀", less ? look->strong : look->faint, Y2_SMALL);
    return x - 8 - sign;
}

void draw_page(const app *a, const char *title, bool has_period) {
    int right = y2_width(a->p) - EDGE;
    y2_fill(a->p, 0, 0, y2_width(a->p), y2_height(a->p), y2_style.background);
    if (look->cut_out) cutout_edge(a->p);
    if (has_period) right = draw_period(a, right) - 12;
    if (look->cut_out && cutout_title(a->p, EDGE, 12, title, right - EDGE)) return;
    if (look->cut_out && cutout_has(title, right - EDGE)) { strong_text(a, EDGE, 12, title, y2_style.text, Y2_NORMAL); return; }
    cut_text(a, EDGE, 12, title, right - EDGE, y2_style.text, Y2_NORMAL);
}

void draw_empty(const app *a, const char *text) {
    int y = 130, row = y2_line_height(Y2_NORMAL) + 2;
    while (*text) {
        char part[256];
        size_t length = y2_text_fit(text, width_of(a), Y2_NORMAL);
        snprintf(part, sizeof(part), "%.*s", (int)length, text);
        y2_text(a->p, (y2_width(a->p) - y2_text_width(part, Y2_NORMAL)) / 2, y, part, y2_style.dim);
        text += length;
        text += *text == ' ';
        y += row;
    }
}

void draw_rail(const app *a, int first, int shown, int count) {
    int room = y2_height(a->p) - TOP - 12;
    if (count <= shown) return;
    int size = room * shown / count < 16 ? 16 : room * shown / count;
    y2_fill(a->p, y2_width(a->p) - 8, TOP + (room - size) * first / (count - shown), 4, size, y2_style.dim);
}

/* Discs make the two round corners; a mark too small for them stays square, and so does one cut out. */
void draw_bar(const app *a, int x, int y, int w, int h, uint32_t colour) {
    int r = h / 2 < 4 ? h / 2 : 4;
    if (look->cut_out || w <= 2 * r) { y2_fill(a->p, x, y, w, h, colour); return; }
    y2_fill(a->p, x, y, w - r, h, colour);
    y2_fill(a->p, x + w - r, y + r, r, h - 2 * r, colour);
    y2_disc(a->p, (float)(x + w - r), (float)(y + r), (float)r, colour);
    y2_disc(a->p, (float)(x + w - r), (float)(y + h - r), (float)r, colour);
}
void draw_column(const app *a, int x, int bottom, int w, int h, uint32_t colour) {
    int r = w / 2 < 4 ? w / 2 : 4, y = bottom - h;
    if (look->cut_out || h <= 2 * r) { y2_fill(a->p, x, y, w, h, colour); return; }
    y2_fill(a->p, x, y + r, w, h - r, colour);
    y2_fill(a->p, x + r, y, w - 2 * r, r, colour);
    y2_disc(a->p, (float)(x + r), (float)(y + r), (float)r, colour);
    y2_disc(a->p, (float)(x + w - r), (float)(y + r), (float)r, colour);
}
