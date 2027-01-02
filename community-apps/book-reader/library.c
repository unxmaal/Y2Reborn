/* The pages around the books: those read last, all of them, and the folders. SPDX-License-Identifier: MIT */
#include "app.h"
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>

/* As in y2reborn.c, whose lists can't wait for a cover. */
enum { LIST_X = 10, LIST_Y = 42, LIST_END = 254, ROW = 45, ROWS = 7, LATEST = 4 };
enum { ALL_BOOKS = -1, FOLDERS = -2, LOOK = -3 };      /* rows that are no book */

bool answered(shelf *s, int answer) {
    if (answer == Y2_MUST_END) s->end = true;
    return answer >= 0;
}

/* ---- A list of books ---- */

typedef struct {
    shelf *s;
    const char *title;
    const int *rows;                 /* books by their number, or one of the above */
    int count, at, first, books;     /* `books`: how many there are in all */
    bool start;                      /* the app's first page */
    cover shown;
    int shown_for;                   /* whose cover that is, or -1 */
} list;

static void state_of(const record *r, char *text, size_t size) {
    if (r->finished) snprintf(text, size, "Finished");
    else if (r->order) snprintf(text, size, "%d %%", r->permille / 10);
    else snprintf(text, size, "New");
}
static void draw_book_mark(y2_program *p, int x, int y) {
    y2_round(p, x, y, 28, 28, 8, 0xFF000000u | Y2_TILE_ORANGE);
    for (int side = -1; side < 2; side += 2) {
        float middle = (float)x + 14, out = middle + (float)side * 7.5f, top = (float)y + 8;
        y2_line(p, middle, top + 2, out, top, 1.8f, 0xFFFFFF);
        y2_line(p, out, top, out, top + 10, 1.8f, 0xFFFFFF);
        y2_line(p, out, top + 10, middle, top + 12.5f, 1.8f, 0xFFFFFF);
    }
    y2_line(p, (float)x + 14, (float)y + 10, (float)x + 14, (float)y + 20, 1.8f, 0xFFFFFF);
}
static void draw_row(const list *l, int index, int y) {
    y2_program *p = l->s->p;
    int what = l->rows[index];
    const record *r = what >= 0 ? &l->s->all[what] : NULL;
    bool focus = index == l->at;
    char note[260], state[24];
    const char *label = r ? r->title : what == ALL_BOOKS ? "All Books" : what == FOLDERS ? "Browse Folders" : "Text";
    if (r) { state_of(r, state, sizeof(state)); snprintf(note, sizeof(note), "%s%s%s", state, *r->author ? " · " : "", r->author); }
    else if (what == ALL_BOOKS) snprintf(note, sizeof(note), "%d book%s", l->books, l->books == 1 ? "" : "s");
    else snprintf(note, sizeof(note), "%s", what == FOLDERS ? "Internal Storage and SD card" : size_names[l->s->as.size]);
    if (focus) y2_round(p, LIST_X, y + 1, LIST_END - LIST_X, ROW - 2, 12, Y2_GLASS);
    if (r) draw_book_mark(p, 22, y + 8);
    else y2_tile(p, what == ALL_BOOKS ? Y2_ICON_PLAYLIST : what == FOLDERS ? Y2_ICON_CARD : Y2_ICON_SETTINGS, 22, y + 8, 28, 8,
                 what == ALL_BOOKS ? Y2_TILE_BLUE : what == FOLDERS ? Y2_TILE_TEAL : Y2_TILE_GREY);
    int room = LIST_END - 64 - (r ? 10 : 30);
    y2_write(p, 64, y + 15 - y2_face_height(Y2_R15) / 2, room, label, focus ? Y2_S15 : Y2_R15, Y2_TEXT, Y2_LEFT);
    y2_write(p, 64, y + 33 - y2_face_height(Y2_R11) / 2, room, note, Y2_R11, Y2_MUTED, Y2_LEFT);
    if (!r) y2_draw_icon(p, Y2_ICON_OPENS, LIST_END - 26, y + 15, 15, Y2_DIM);
}
static void draw_card(const list *l) {
    static const char *const hints[] = {"Copy books into a folder named Books, over USB or with Wi-Fi Share. They are listed here from A to Z.", "Open a book that lies in another folder.",
                                        "Text size, font, line spacing and the colour of the page."};
    y2_program *p = l->s->p;
    int what = l->rows[l->at], middle = Y2_CARD_X + Y2_CARD_W / 2;
    y2_round(p, 268, LIST_Y, 202, 308, 16, Y2_GLASS_FAINT);
    if (what < 0) {
        y2_write(p, Y2_CARD_X, Y2_CARD_Y, Y2_CARD_W, what == ALL_BOOKS ? "All Books" : what == FOLDERS ? "Browse Folders" : "Text",
                 Y2_S15, Y2_TEXT, Y2_LEFT);
        y2_write_lines(p, Y2_CARD_X, Y2_CARD_Y + 30, Y2_CARD_W, 12, hints[-what - 1], Y2_R13, Y2_MUTED, Y2_LEFT);
        return;
    }
    const record *r = &l->s->all[what];
    if (l->shown_for == what) draw_cover(p, r, &l->shown, middle, Y2_CARD_Y);
    int y = y2_write_lines(p, Y2_CARD_X, Y2_CARD_Y + COVER_H + 10, Y2_CARD_W, 2, r->title, Y2_S15, Y2_TEXT, Y2_MIDDLE);
    y2_write(p, Y2_CARD_X, y + 2, Y2_CARD_W, r->author, Y2_R11, Y2_MUTED, Y2_MIDDLE);
    if (r->order && !r->finished) y2_bar(p, Y2_CARD_X + 10, Y2_CARD_END - 8, Y2_CARD_W - 20, 4, r->permille);
}
static void draw_list(const list *l) {
    y2_page(l->s->p, l->title, !l->start);
    for (int i = l->first; i < l->count && i < l->first + ROWS; i++) draw_row(l, i, LIST_Y + (i - l->first) * ROW);
    y2_rail(l->s->p, LIST_END + 5, LIST_Y, ROWS * ROW - 7, l->first, ROWS, l->count);
    draw_card(l);
    y2_present(l->s->p);
}
static void drop_cover(list *l) { free(l->shown.pixels); l->shown = (cover){0}; l->shown_for = -1; }
/* A kept cover comes at once; one that has to be made waits until the wheel rests. True when there is one to draw. */
static bool bring_cover(list *l, bool rests) {
    int what = l->rows[l->at];
    if (what < 0 || l->shown_for == what) return false;
    drop_cover(l);
    if (!cover_kept(l->s, what, &l->shown)) {
        if (!rests && format_of(l->s->all[what].path)->names_itself) return false;
        if (format_of(l->s->all[what].path)->names_itself) { cover_look(l->s, what, NULL); cover_kept(l->s, what, &l->shown); }
    }
    l->shown_for = what;
    return true;
}
/* The row chosen, Y2_WENT_BACK or Y2_MUST_END. */
static int choose(list *l) {
    l->shown_for = -1;
    for (bool draw = true;;) {
        l->first = l->at < l->first ? l->at : l->at >= l->first + ROWS ? l->at - ROWS + 1 : l->first;
        if (draw) { bring_cover(l, false); draw_list(l); }
        bool waits = l->rows[l->at] >= 0 && l->shown_for != l->rows[l->at] && y2_lit(l->s->p);
        y2_event e = y2_wait(l->s->p, waits ? 250 : -1);
        draw = e.kind == Y2_REDRAW || (e.kind == Y2_NOTHING && bring_cover(l, true));
        int to = l->at, said = e.kind == Y2_END ? Y2_MUST_END : e.kind == Y2_RELEASED && e.button == Y2_BACK ? Y2_WENT_BACK : 0;
        if (said || (e.kind == Y2_PRESSED && e.button == Y2_SELECT)) { drop_cover(l); return said ? said : l->at; }
        if (e.kind != Y2_PRESSED) continue;
        to += e.button == Y2_WHEEL_ON ? 1 : e.button == Y2_WHEEL_BACK ? -1 : e.button == Y2_NEXT ? ROWS : e.button == Y2_PREVIOUS ? -ROWS : 0;
        to = to < 0 ? 0 : to >= l->count ? l->count - 1 : to;
        draw |= to != l->at;
        l->at = to;
    }
}

/* ---- The pages ---- */

static const shelf *sorted;          /* for qsort() */
static int by_title(const void *a, const void *b) { return strcasecmp(sorted->all[*(const int *)a].title, sorted->all[*(const int *)b].title); }
static int latest_first(const void *a, const void *b) { return sorted->all[*(const int *)b].order - sorted->all[*(const int *)a].order; }
static int *books_of(const shelf *s, bool begun, int *count) {
    int *rows = must(malloc(((size_t)s->count + LATEST) * sizeof(*rows)));
    *count = 0;
    for (int i = 0; i < s->count; i++) if (s->all[i].there && (!begun || (s->all[i].order && !s->all[i].finished))) rows[(*count)++] = i;
    sorted = s;
    if (*count) qsort(rows, (size_t)*count, sizeof(*rows), begun ? latest_first : by_title);
    return rows;
}
static void all_books(shelf *s) {
    list l = {.s = s, .title = "All Books"};
    int *rows = books_of(s, false, &l.count);
    l.rows = rows;
    l.books = l.count;
    while (l.count && !s->end && answered(s, choose(&l))) read_book(s, rows[l.at]);
    free(rows);
}
static void browse(shelf *s, const char *folder, const char *title, int deep) {
    y2_entry *found;
    int all = y2_list(s->p, folder, &found), count = 0;
    if (all < 0) { answered(s, y2_message(s->p, title, errno == ENOENT ? "There is no SD card." : strerror(errno))); return; }
    y2_item *items = must(calloc((size_t)all + 1, sizeof(*items)));
    for (int i = 0; i < all; i++) {
        if (!found[i].folder && !format_of(found[i].name)) continue;
        found[count] = found[i];
        items[count] = (y2_item){.label = found[count].name, .note = found[count].folder ? "›" : NULL};
        count++;
    }
    if (!count) answered(s, y2_message(s->p, title, "There are no books in this folder."));
    for (int at = 0; count && !s->end && answered(s, at = y2_menu(s->p, title, items, count, at));) {
        char path[1024];
        if ((size_t)snprintf(path, sizeof(path), "%s/%s", folder, found[at].name) >= sizeof(path)) continue;
        if (found[at].folder) { if (deep < 16) browse(s, path, found[at].name, deep + 1); continue; }
        int which = record_of(s, path);
        if (which < 0) { answered(s, y2_message(s->p, title, "The name of this file is too long.")); continue; }
        s->all[which].there = true;
        read_book(s, which);
    }
    free(items);
    free(found);
}
static void storages(shelf *s) {
    static const y2_item items[] = {{"Internal Storage", "›"}, {"SD Card", "›"}};
    for (int at = 0; !s->end && answered(s, at = y2_menu(s->p, "Browse Folders", items, 2, at));) browse(s, at ? "sd" : "internal", items[at].label, 0);
}
void library(shelf *s) {
    for (int at = 0; !s->end;) {
        list l = {.s = s, .title = "Books", .start = true, .at = at};
        int *all = books_of(s, false, &l.books), *rows = books_of(s, true, &l.count);
        free(all);
        if (l.count > LATEST) l.count = LATEST;
        rows[l.count++] = ALL_BOOKS;
        rows[l.count++] = FOLDERS;
        rows[l.count++] = LOOK;
        l.rows = rows;
        if (l.at >= l.count) l.at = 0;
        int answer = choose(&l), what = answer >= 0 ? rows[answer] : 0;
        free(rows);
        if (!answered(s, answer)) return;
        at = what >= 0 ? 0 : l.at;    /* the book that was read is the first now */
        if (what >= 0) read_book(s, what);
        else if (what == ALL_BOOKS) { all_books(s); at = 0; }
        else if (what == FOLDERS) storages(s);
        else look_page(s);
    }
}
