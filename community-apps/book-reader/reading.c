/* A book that is read: its pages, chapters, bookmarks and the menu. SPDX-License-Identifier: MIT */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "app.h"
#include "markup.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

enum { REST = 220,                   /* ms after a page in which the wheel doesn't turn the next: a flick is one page */
       SAVE_EVERY = 10, MARKS_IN_BOOK = 200, EDGE = 20, TOP = 12, FOOT = 338 };

typedef struct {
    shelf *s;
    int which;                       /* in the shelf */
    book *b;
    chapter c;
    layout l;
    int part, page, unsaved;
    int64_t turned;
} reading;

/* ---- Places ---- */

static uint32_t place(const reading *r) { return page_start(&r->l, r->page); }
static uint32_t page_end(const reading *r) { return r->page + 1 < r->l.page_count ? page_start(&r->l, r->page + 1) : (uint32_t)r->c.size + 1; }
static bool is_last(const reading *r) { return r->part == r->b->count - 1 && r->page == r->l.page_count - 1; }
static void note_place(reading *r) {
    record *now = &r->s->all[r->which];
    now->part = r->part;
    now->at = place(r);
    now->finished = is_last(r);
    now->permille = now->finished ? 1000 : how_far(r->b, r->part, now->at, r->c.size);
}
static void save_place(reading *r) { if (r->unsaved) save_books(r->s); r->unsaved = 0; }
static void lay(reading *r, uint32_t at) {
    lay_out(&r->l, &r->c, r->b, (area){EDGE, TOP, y2_width(r->s->p) - 2 * EDGE, FOOT - TOP - 8}, r->s->as);
    r->page = page_of(&r->l, at);
}
static void load_part(reading *r, int part) {
    static const char damaged[] = "<p><i>This part of the book is damaged.</i></p>";
    chapter_free(&r->c);
    r->part = part;
    if (!r->b->format->read(r->b, part, &r->c)) read_document(&r->c, damaged, sizeof(damaged) - 1, "", NULL);
}
static void go(reading *r, int part, uint32_t at) {
    part = part < 0 ? 0 : part >= r->b->count ? r->b->count - 1 : part;
    if (part != r->part || !r->c.text) load_part(r, part);
    lay(r, at);
    note_place(r);
    if (at < page_end(r)) r->s->all[r->which].at = at;       /* not the page's start, or it would creep back with every text size */
    r->unsaved++;
}
/* Parts with nothing in them, such as a title page whose picture is missing, are passed over. */
static bool turn(reading *r, int by) {
    if (r->page + by >= 0 && r->page + by < r->l.page_count) r->page += by;
    else {
        int part = r->part, from = r->part;
        uint32_t at = place(r);
        do part += by; while (part >= 0 && part < r->b->count && (load_part(r, part), !r->c.count));
        if (part < 0 || part >= r->b->count) { go(r, from, at); return false; }
        lay(r, by > 0 ? 0 : UINT32_MAX);
    }
    note_place(r);
    if (++r->unsaved >= SAVE_EVERY) save_place(r);
    return true;
}

/* ---- Chapters ---- */

/* The entry of the contents a place is in, or -1. */
static int entry_at(const reading *r, uint32_t at) {
    int found = -1;
    for (int i = 0; i < r->b->entries; i++) {
        const entry *e = &r->b->contents[i];
        if (e->part < r->part || (e->part == r->part && entry_start(e, &r->c) <= at)) found = i;
    }
    return found;
}
static void go_entry(reading *r, int which) {
    const entry *e = &r->b->contents[which];
    if (e->part != r->part) load_part(r, e->part);
    go(r, e->part, entry_start(e, &r->c));
}
static void next_chapter(reading *r) {
    int now = entry_at(r, page_end(r) - 1);
    if (now + 1 < r->b->entries) go_entry(r, now + 1);
    else if (!r->b->entries && r->part + 1 < r->b->count) go(r, r->part + 1, 0);
}
/* Back to the beginning of this one first, as with songs. */
static void last_chapter(reading *r) {
    uint32_t from = place(r);
    int part = r->part, now = entry_at(r, page_end(r) - 1);
    if (!r->b->entries) { go(r, r->page ? part : part - 1, 0); return; }
    if (now < 0) { go(r, 0, 0); return; }
    go_entry(r, now);
    if (r->part < part || place(r) < from) return;
    if (now) go_entry(r, now - 1); else go(r, 0, 0);
}
static void left_text(const reading *r, char *text, size_t size) {
    uint32_t end = UINT32_MAX;
    bool known = !r->b->entries || r->part == r->b->count - 1;
    int now = entry_at(r, place(r));
    for (int i = 0; i < r->b->entries; i++) {
        const entry *e = &r->b->contents[i];
        uint32_t start = e->part == r->part ? entry_start(e, &r->c) : 0;
        if (e->part == r->part + 1) known = true;
        if (start > place(r) && start < end) { end = start; known = true; }
    }
    int left = page_of(&r->l, end == UINT32_MAX ? end : end - 1) - r->page;
    if (!known) snprintf(text, size, "%s", now >= 0 ? r->b->contents[now].title : "");       /* it goes on in the next part */
    else if (!left) snprintf(text, size, "Last page of the chapter");
    else snprintf(text, size, "%d page%s left in the chapter", left, left == 1 ? "" : "s");
}

/* ---- Bookmarks ---- */

static int mark_here(const reading *r) {
    for (int i = 0; i < r->s->mark_count; i++) {
        const bookmark *m = &r->s->marks[i];
        if (m->book == r->which && m->part == r->part && m->at >= place(r) && m->at < page_end(r)) return i;
    }
    return -1;
}
static void drop_mark(shelf *s, int which) {
    memmove(&s->marks[which], &s->marks[which + 1], (size_t)(s->mark_count - which - 1) * sizeof(*s->marks));
    s->mark_count--;
    save_marks(s);
}
static int marks_of(const reading *r) { int n = 0; for (int i = 0; i < r->s->mark_count; i++) n += r->s->marks[i].book == r->which; return n; }
static void first_words(const reading *r, char *words, size_t size) {
    size_t used = 0;
    for (uint32_t i = place(r); i < r->c.size && i < page_end(r) && used + 5 < size; i++) if ((unsigned char)r->c.text[i] >= MARKS) words[used++] = r->c.text[i];
    while (used && (words[used - 1] & 0xC0) == 0x80) used--;
    if (used && (unsigned char)words[used - 1] >= 0xC0) used--;            /* half a character */
    words[used] = 0;
    tidy(words);
}
static void switch_mark(reading *r) {
    shelf *s = r->s;
    int which = mark_here(r);
    if (which >= 0) { drop_mark(s, which); return; }
    if (marks_of(r) >= MARKS_IN_BOOK) { answered(s, y2_message(s->p, "Bookmarks", "This book has 200 bookmarks. Remove one first.")); return; }
    s->marks = grown(s->marks, s->mark_count, &s->mark_room, sizeof(*s->marks));
    bookmark *m = &s->marks[s->mark_count++];
    *m = (bookmark){.book = r->which, .part = r->part, .at = place(r), .permille = s->all[r->which].permille};
    first_words(r, m->words, sizeof(m->words));
    save_marks(s);
    save_place(r);                   /* the book has to be known for its bookmarks to be found */
}

/* ---- The page ---- */

static void draw(reading *r) {
    y2_program *p = r->s->p;
    const paper *on = &papers[r->s->as.paper];
    char left[300], far[16];
    int w = y2_width(p);
    y2_fill(p, 0, 0, w, y2_height(p), on->paper);
    draw_page(p, &r->l, &r->c, r->b, r->page);
    left_text(r, left, sizeof(left));
    snprintf(far, sizeof(far), "%d %%", r->s->all[r->which].permille / 10);
    y2_write(p, EDGE, FOOT, w - 2 * EDGE - 60, left, Y2_R11, on->faint, Y2_LEFT);
    y2_write(p, w - EDGE - 50, FOOT, 50, far, Y2_R11, on->faint, Y2_RIGHT);
    if (mark_here(r) >= 0) {
        y2_fill(p, w - 16, 0, 9, 20, Y2_BLUE);
        for (int i = 0; i < 4; i++) y2_fill(p, w - 12 - i, 19 - i, 1 + 2 * i, 1, i ? Y2_BLUE : on->paper);
    }
    y2_present(p);
}

/* ---- The menu ---- */

/* These three: true when a place was chosen. */
static bool contents_page(reading *r) {
    int count = r->b->entries, now = entry_at(r, page_end(r) - 1);
    if (!count) { answered(r->s, y2_message(r->s->p, "Contents", "This book has no list of chapters.")); return false; }
    y2_item *items = must(calloc((size_t)count, sizeof(*items)));
    char (*labels)[280] = must(malloc((size_t)count * sizeof(*labels)));
    for (int i = 0; i < count; i++) {
        int depth = r->b->contents[i].depth < 0 ? 0 : r->b->contents[i].depth > 4 ? 4 : r->b->contents[i].depth;
        snprintf(labels[i], sizeof(*labels), "%*s%s", depth * 4, "", r->b->contents[i].title);
        items[i] = (y2_item){.label = labels[i], .note = i == now ? "Here" : NULL};
    }
    int at = y2_menu(r->s->p, "Contents", items, count, now < 0 ? 0 : now);
    bool chosen = answered(r->s, at);
    if (chosen) go_entry(r, at);
    free(items);
    free(labels);
    return chosen;
}
static bool marks_page(reading *r) {
    shelf *s = r->s;
    int count = 0, which[MARKS_IN_BOOK];
    y2_item items[MARKS_IN_BOOK];
    char notes[MARKS_IN_BOOK][16];
    for (int i = 0; i < s->mark_count && count < MARKS_IN_BOOK; i++) if (s->marks[i].book == r->which) which[count++] = i;
    for (int i = 1; i < count; i++)  /* in the book's order */
        for (int j = i; j && s->marks[which[j]].permille < s->marks[which[j - 1]].permille; j--) { int t = which[j]; which[j] = which[j - 1]; which[j - 1] = t; }
    for (int i = 0; i < count; i++) {
        const bookmark *m = &s->marks[which[i]];
        snprintf(notes[i], sizeof(notes[i]), "%d %%", m->permille / 10);
        items[i] = (y2_item){.label = *m->words ? m->words : "Picture", .note = notes[i]};
    }
    if (!count) { answered(s, y2_message(s->p, "Bookmarks", "Press Play while you read to set a bookmark, and again to remove it.")); return false; }
    int at = y2_menu(s->p, "Bookmarks", items, count, 0);
    if (!answered(s, at)) return false;
    go(r, s->marks[which[at]].part, s->marks[which[at]].at);
    return true;
}
static bool far_page(reading *r) {
    y2_program *p = r->s->p;
    int percent = r->s->all[r->which].permille / 10, w = y2_width(p);
    for (bool again = true;;) {
        if (again) {
            char text[16];
            snprintf(text, sizeof(text), "%d %%", percent);
            y2_page(p, "Go To", true);
            y2_write(p, 0, 120, w, text, Y2_S46, Y2_TEXT, Y2_MIDDLE);
            y2_bar(p, 90, 200, w - 180, 6, percent * 10);
            y2_present(p);
        }
        y2_event e = y2_wait(p, -1);
        again = e.kind == Y2_REDRAW;
        if (e.kind == Y2_END) { r->s->end = true; return false; }
        if (e.kind == Y2_RELEASED && e.button == Y2_BACK) return false;
        if (e.kind != Y2_PRESSED) continue;
        if (e.button == Y2_SELECT) break;
        percent += e.button == Y2_WHEEL_ON ? 1 : e.button == Y2_WHEEL_BACK ? -1 : e.button == Y2_NEXT ? 10 : e.button == Y2_PREVIOUS ? -10 : 0;
        percent = percent < 0 ? 0 : percent > 100 ? 100 : percent;
        again = true;
    }
    float inside;
    int part = part_at(r->b, percent * 10, &inside);
    if (part != r->part) load_part(r, part);
    go(r, part, (uint32_t)(inside * (float)r->c.size));
    return true;
}
static void draw_menu_card(y2_program *p, void *with, int row) {
    const reading *r = with;
    const record *now = &r->s->all[r->which];
    cover c;
    (void)row;
    cover_kept(r->s, r->which, &c);
    draw_cover(p, now, &c, Y2_CARD_X + Y2_CARD_W / 2, Y2_CARD_Y);
    free(c.pixels);
    int y = y2_write_lines(p, Y2_CARD_X, Y2_CARD_Y + COVER_H + 10, Y2_CARD_W, 2, now->title, Y2_S15, Y2_TEXT, Y2_MIDDLE);
    y2_write(p, Y2_CARD_X, y + 2, Y2_CARD_W, now->author, Y2_R11, Y2_MUTED, Y2_MIDDLE);
    y2_bar(p, Y2_CARD_X + 10, Y2_CARD_END - 8, Y2_CARD_W - 20, 4, now->permille);
}
static void menu(reading *r) {
    shelf *s = r->s;
    for (int at = 0; !s->end;) {
        char marks[24], far[16];
        int count = marks_of(r), now = entry_at(r, place(r));
        snprintf(marks, sizeof(marks), count ? "%d" : "None", count);
        snprintf(far, sizeof(far), "%d %%", s->all[r->which].permille / 10);
        const y2_row rows[] = {
            {.label = "Contents", .note = now >= 0 ? r->b->contents[now].title : "Chapters", .icon = Y2_ICON_PLAYLIST, .colour = Y2_TILE_BLUE, .opens = true},
            {.label = "Bookmarks", .note = marks, .icon = Y2_ICON_HEART, .colour = Y2_TILE_ORANGE, .opens = true},
            {.label = "Go To", .note = far, .icon = Y2_ICON_SEARCH, .colour = Y2_TILE_TEAL, .opens = true},
            {.label = "Text", .note = size_names[s->as.size], .icon = Y2_ICON_SETTINGS, .colour = Y2_TILE_GREY, .opens = true}};
        at = y2_halves_menu(s->p, &(y2_halves){.title = "Book", .rows = rows, .count = 4, .card = draw_menu_card, .with = r}, at);
        if (!answered(s, at)) return;
        if (at == 3) { look_page(s); lay(r, s->all[r->which].at); }
        else if (at == 0 ? contents_page(r) : at == 1 ? marks_page(r) : far_page(r)) return;
    }
}

/* ---- Reading ---- */

/* True when something changed on the page. */
static bool press(reading *r, int button) {
    bool wheel = button == Y2_WHEEL_ON || button == Y2_WHEEL_BACK;
    if (wheel && y2_ms() - r->turned < REST) return false;
    switch (button) {
    case Y2_WHEEL_ON: case Y2_VOLUME_DOWN: case Y2_WHEEL_BACK: case Y2_VOLUME_UP: {
        bool turns = turn(r, button == Y2_WHEEL_ON || button == Y2_VOLUME_DOWN ? 1 : -1);
        r->turned = y2_ms();
        return turns;
    }
    case Y2_NEXT: next_chapter(r); return true;
    case Y2_PREVIOUS: last_chapter(r); return true;
    case Y2_PLAY: switch_mark(r); return true;
    case Y2_SELECT: menu(r); return true;
    default: return false;
    }
}
static void read_on(reading *r) {
    for (bool again = true; !r->s->end;) {
        if (again) draw(r);
        y2_event e = y2_wait(r->s->p, -1);
        again = e.kind == Y2_REDRAW;
        if (e.kind == Y2_END) r->s->end = true;
        if (e.kind == Y2_RELEASED && e.button == Y2_BACK) return;
        if (e.kind == Y2_PRESSED) again = press(r, e.button);
        if (!y2_lit(r->s->p)) save_place(r);
    }
}
void read_book(shelf *s, int which) {
    const char *problem;
    record *now = &s->all[which];
    cover kept;
    y2_working(s->p, now->title, -1);
    reading r = {.s = s, .which = which, .part = -1, .b = book_open(s->p, now->path, &problem)};
    if (!r.b) { answered(s, y2_message(s->p, now->title, problem)); return; }
    bool changed = strcmp(now->title, r.b->title) != 0;
    learn(s, which, r.b);
    if (!cover_kept(s, which, &kept) || changed) cover_look(s, which, r.b);
    free(kept.pixels);
    for (int i = 0; i < s->count; i++) if (s->all[i].order >= now->order && i != which) now->order = s->all[i].order + 1;
    if (!now->order) now->order = 1;
    if (now->finished) go(&r, 0, 0); else go(&r, now->part, now->at);
    if (!r.c.count) turn(&r, 1);
    read_on(&r);
    save_place(&r);
    forget_pictures();
    layout_free(&r.l);
    chapter_free(&r.c);
    book_close(r.b);
}
