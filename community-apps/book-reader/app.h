/* What the pages share. SPDX-License-Identifier: MIT */
#ifndef APP_H
#define APP_H
#include "page.h"
#include "y2reborn.h"

typedef struct {
    char path[512], title[192], author[192];
    int part, permille, order;       /* `order`: the higher, the later it was read; 0: never */
    uint32_t at;
    bool finished, known;            /* `known`: title and author were read from the file */
    bool there;                      /* seen since the app was opened; not saved */
} record;
typedef struct { int book, part, permille; uint32_t at; char words[96]; } bookmark;

typedef struct {
    y2_program *p;
    record *all;
    bookmark *marks;
    int count, room, mark_count, mark_room;
    taste as;
    bool end;                        /* the app was told to end */
} shelf;

/* keep.c: what is saved */
void load_shelf(shelf *);
void save_books(const shelf *);
void save_marks(const shelf *);
void save_taste(const shelf *);
int record_of(shelf *, const char *path);                        /* its number, made when it is new; -1: too long a path */
void look_for_books(shelf *);                                    /* in the folders "Books" */
void learn(shelf *, int which, const book *);                    /* title and author */

/* cover.c */
enum { COVER_W = 126, COVER_H = 178 };
typedef struct { int w, h; uint32_t *pixels; } cover;            /* NULL: the book has none */
bool cover_kept(shelf *, int which, cover *);                    /* false: not looked for yet */
void cover_look(shelf *, int which, book *);                     /* and keep it; `book` may be NULL */
/* The cover with its middle at x, or one made from the title. */
void draw_cover(y2_program *, const record *, const cover *, int x, int y);

/* library.c */
void library(shelf *);
bool answered(shelf *, int answer);                              /* a row or button was chosen; sees to Y2_MUST_END */

/* reading.c */
void read_book(shelf *, int which);

/* look.c */
void look_page(shelf *);
#endif
