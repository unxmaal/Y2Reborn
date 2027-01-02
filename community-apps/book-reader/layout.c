/* Breaks a chapter into lines and pages, and draws them. SPDX-License-Identifier: MIT */
#include "page.h"
#include <math.h>
#include <stdlib.h>
#include <string.h>

const char *const size_names[SIZES] = {"Small", "Medium", "Large", "Larger", "Largest"};
const char *const family_names[FAMILIES] = {"Literata", "Open Sans"};
const char *const spacing_names[SPACINGS] = {"Tight", "Normal", "Wide"};
const paper papers[PAPERS] = {{"Dark", 0x06070A, 0xD9DADF, 0x7C808B}, {"Sepia", 0xF1E6D0, 0x3A2E22, 0x8F7F69}, {"Light", 0xF8F8F6, 0x17181B, 0x85878D}};

static const int heights[SIZES] = {16, 18, 21, 24, 28};
static const float spacings[SPACINGS] = {1.26f, 1.42f, 1.66f};       /* lines, in heights of the letters */

/* ---- Text ---- */

static unsigned next_code(const char **at) {
    const unsigned char *s = (const unsigned char *)*at;
    int more = *s < 0xC0 ? 0 : *s < 0xE0 ? 1 : *s < 0xF0 ? 2 : 3;
    unsigned code = more ? *s & (0x3Fu >> more) : *s;
    for (s++; more && *s; more--) code = code << 6 | (*s++ & 63);
    *at = (const char *)s;
    return code;
}
static uint8_t marked(uint8_t style, unsigned mark) {
    switch (mark) {
    case BOLD_ON: return style | BOLD;
    case BOLD_OFF: return style & (uint8_t)~BOLD;
    case ITALIC_ON: return style | ITALIC;
    case ITALIC_OFF: return style & (uint8_t)~ITALIC;
    default: return style;
    }
}
static int height_of(taste as, const block *b) {
    static const float larger[] = {1, 1.5f, 1.3f, 1.15f, 1.05f, 1, 1};
    return (int)lroundf((float)heights[as.size] * (b->kind == HEADING ? larger[b->level < 7 ? b->level : 6] : b->as_is ? 0.85f : 1));
}
static int line_height(taste as, const block *b) {
    return (int)lroundf((float)height_of(as, b) * (b->kind == HEADING ? 1.3f : spacings[as.spacing]));
}
static unsigned peek(const char *at, const char *end) {       /* the character that will stand beside, past any marks */
    while (at < end && (unsigned char)*at < MARKS) at++;
    return at < end ? next_code(&at) : 0;
}

/* ---- Lines ---- */

typedef struct { layout *l; const chapter *c; book *b; int y; } flow;

static void add_line(flow *f, line made, int height) {
    layout *l = f->l;
    if (!l->page_count || f->y + height > l->in.h) {
        l->pages = grown(l->pages, l->page_count, &l->page_room, sizeof(*l->pages));
        l->pages[l->page_count++] = l->count;
        f->y = 0;
    }
    made.y = f->y;
    l->lines = grown(l->lines, l->count, &l->room, sizeof(*l->lines));
    l->lines[l->count++] = made;
    f->y += height;
}
/* How far a line from `start` reaches into `room`, and where the next begins. */
typedef struct { uint32_t end, next; uint8_t style; int width; } reach;
static reach reach_of(const flow *f, const block *b, uint32_t start, uint8_t style, int room) {
    const char *text = f->c->text, *stop = text + b->end, *first = text + start;
    int height = height_of(f->l->as, b), width = 0;
    reach best = {0};
    face *now = face_of(f->l->as.family, style, height);
    for (const char *at = first, *after; at < stop; at = after) {
        after = at;
        unsigned code = next_code(&after);
        if (code < MARKS) { style = marked(style, code); now = face_of(f->l->as.family, style, height); continue; }
        uint32_t here = (uint32_t)(at - text), then = (uint32_t)(after - text);
        if (code == '\n') return (reach){here, then, style, width};
        if (code == ' ') best = (reach){here, then, style, width};
        int wide = advance(now, code, peek(after, stop));
        if (width + wide > room && code != ' ' && width) return best.next ? best : (reach){here, here, style, width};
        width += wide;
        bool breaks = code == '-' || code == 0x2013 || code == 0x2014 || code == '/' || code >= 0x2E80;
        if (breaks || (code == SOFT_HYPHEN && width + advance(now, '-', 0) <= room)) best = (reach){then, then, style, width};
    }
    return (reach){b->end, b->end, style, width};
}
static void add_text(flow *f, const block *b, int index, bool indented) {
    uint8_t style = b->kind == HEADING ? BOLD : REGULAR;
    int height = height_of(f->l->as, b), tall = line_height(f->l->as, b), left = b->indent * height, first = indented ? height * 5 / 4 : 0;
    if (left > f->l->in.w / 3) left = f->l->in.w / 3;
    for (uint32_t at = b->start; at < b->end;) {
        int x = left + first, room = (f->l->in.w - x) * 64;
        reach r = reach_of(f, b, at, style, room);
        if (b->centre) x += (room - r.width) / 128;
        add_line(f, (line){.start = at, .end = r.end, .x = x, .block = index, .style = style}, tall);
        at = r.next;
        style = r.style;
        first = 0;
    }
}

/* ---- Pictures ---- */

enum { KEPT = 2 };
static struct { char name[1024]; int w, h; uint32_t *pixels; } kept[KEPT];
static int next_kept;
void forget_pictures(void) { for (int i = 0; i < KEPT; i++) { free(kept[i].pixels); kept[i].pixels = NULL; *kept[i].name = 0; } }

static char *picture_name(const chapter *c, const block *b) { return copy_of(c->text + b->start, b->end - b->start); }
/* Large ones are made to fit; small ones stay as they are. */
static bool fitted(const flow *f, const block *b, int *w, int *h) {
    size_t size = 0;
    char *name = picture_name(f->c, b), *data = f->b ? f->b->format->picture(f->b, name, &size) : NULL;
    bool good = data && picture_size(data, size, w, h);
    free(name);
    free(data);
    if (!good || *w < 8 || *h < 8) return false;              /* a pixel to count readers, or a line */
    float scale = fminf(1, fminf((float)f->l->in.w / (float)*w, (float)f->l->in.h / (float)*h));
    *w = (int)fmaxf(1, (float)*w * scale);
    *h = (int)fmaxf(1, (float)*h * scale);
    return true;
}
static void draw_picture(y2_program *p, const chapter *c, const block *b, book *from, int x, int y, int w, int h) {
    char *name = picture_name(c, b);
    int i = 0;
    while (i < KEPT && !(kept[i].pixels && kept[i].w == w && kept[i].h == h && !strcmp(kept[i].name, name))) i++;
    if (i == KEPT) {
        size_t size = 0;
        char *data = from->format->picture(from, name, &size);
        i = next_kept;
        next_kept = (next_kept + 1) % KEPT;
        free(kept[i].pixels);
        kept[i].pixels = data ? picture_fitted(data, size, w, h, false) : NULL;
        kept[i].w = w; kept[i].h = h;
        strncpy(kept[i].name, name, sizeof(kept[i].name) - 1);
        free(data);
    }
    if (kept[i].pixels) y2_image(p, x, y, w, h, kept[i].pixels);
    free(name);
}

/* ---- Pages ---- */

void lay_out(layout *l, const chapter *c, book *b, area in, taste as) {
    layout_free(l);
    l->in = in;
    l->as = as;
    flow f = {.l = l, .c = c, .b = b};
    int plain = line_height(as, &(block){.kind = TEXT});
    for (int i = 0; i < c->count; i++) {
        const block *now = &c->blocks[i], *last = i ? now - 1 : NULL;
        bool top = !f.y, heading = now->kind == HEADING, after_heading = last && last->kind == HEADING;
        if (!top && heading && !after_heading) {
            f.y += plain * 3 / 4;
            if (f.y + line_height(as, now) + 2 * plain > in.h) f.y = in.h;       /* not alone at the end of a page */
        } else if (!top && (now->gap || after_heading || now->kind == PICTURE || last->kind == PICTURE)) f.y += plain / 2;
        if (now->kind == RULE) { add_line(&f, (line){.start = now->start, .end = now->start, .block = i}, plain); continue; }
        if (now->kind == PICTURE) {
            int w, h;
            if (fitted(&f, now, &w, &h)) add_line(&f, (line){.start = now->start, .end = now->end, .x = (in.w - w) / 2, .block = i, .w = w, .h = h}, h);
            continue;
        }
        bool follows = last && last->kind == TEXT && !last->item && !last->centre && !last->as_is;
        add_text(&f, now, i, now->kind == TEXT && follows && !now->gap && !now->centre && !now->item && !now->as_is);
    }
    if (!l->page_count) add_line(&f, (line){.block = -1}, 0);
}
void layout_free(layout *l) {
    free(l->lines);
    free(l->pages);
    *l = (layout){0};
}
int page_of(const layout *l, uint32_t at) {
    int page = 0;
    while (page + 1 < l->page_count && page_start(l, page + 1) <= at) page++;
    return page;
}
uint32_t page_start(const layout *l, int page) { return l->lines[l->pages[page]].start; }

static void draw_line(y2_program *p, const layout *l, const chapter *c, const line *at) {
    const block *b = &c->blocks[at->block];
    const char *text = c->text + at->start, *end = c->text + at->end;
    int height = height_of(l->as, b), x = (l->in.x + at->x) * 64;
    int base = l->in.y + at->y + height + (line_height(l->as, b) - height) / 3;
    uint8_t style = at->style;
    face *now = face_of(l->as.family, style, height);
    unsigned code = 0;
    while (text < end) {
        code = next_code(&text);
        if (code < MARKS) { style = marked(style, code); now = face_of(l->as.family, style, height); continue; }
        if (code > ' ' && code != SOFT_HYPHEN) draw_letter(p, now, x, base, code, papers[l->as.paper].ink);
        x += advance(now, code, peek(text, end));
    }
    if (code == SOFT_HYPHEN) draw_letter(p, now, x, base, '-', papers[l->as.paper].ink);
}
void draw_page(y2_program *p, const layout *l, const chapter *c, book *b, int page) {
    int end = page + 1 < l->page_count ? l->pages[page + 1] : l->count;
    for (int i = l->pages[page]; i < end; i++) {
        const line *at = &l->lines[i];
        if (at->block < 0) continue;
        const block *from = &c->blocks[at->block];
        int y = l->in.y + at->y;
        if (from->kind == RULE) y2_fill(p, l->in.x + l->in.w / 2 - 30, y + line_height(l->as, from) / 2, 60, 1, papers[l->as.paper].faint);
        else if (from->kind == PICTURE) draw_picture(p, c, from, b, l->in.x + at->x, y, at->w, at->h);
        else draw_line(p, l, c, at);
    }
}
