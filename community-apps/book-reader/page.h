/* Letters, lines and pages. SPDX-License-Identifier: MIT */
#ifndef PAGE_H
#define PAGE_H
#include "book.h"

enum { SIZES = 5, FAMILIES = 2, SPACINGS = 3, PAPERS = 3 };
typedef struct { int size, family, spacing, paper; } taste;      /* which of each */
typedef struct { const char *name; uint32_t paper, ink, faint; } paper;
extern const paper papers[PAPERS];
extern const char *const size_names[SIZES], *const family_names[FAMILIES], *const spacing_names[SPACINGS];

/* ---- type.c ----
 * The SDK's fonts put letters on whole pixels. In a whole page of text that shows as uneven gaps, so here they stand on
 * quarters of a pixel, with the font's own kerning. Widths are in 1/64 pixels. */
enum { REGULAR, BOLD, ITALIC, BOLD_ITALIC, STYLES };
typedef struct face face;
bool type_open(void);                                            /* reads the fonts from `assets` */
face *face_of(int family, int style, int height);                /* `height` of the letters, in pixels */
int advance(face *, unsigned code, unsigned next);
void draw_letter(y2_program *, face *, int x, int base, unsigned code, uint32_t colour);      /* x in 1/64 pixels */

/* ---- layout.c ---- */
typedef struct { uint32_t start, end; int x, y, block; int w, h; uint8_t style; } line;     /* y inside its page; w and h: a picture's */
typedef struct { int x, y, w, h; } area;
typedef struct {
    line *lines;
    int *pages;                      /* the first line of each */
    int count, room, page_count, page_room;
    area in;
    taste as;
} layout;
/* `b` may be NULL when there are no pictures. */
void lay_out(layout *, const chapter *, book *b, area, taste);
void layout_free(layout *);
int page_of(const layout *, uint32_t at);
uint32_t page_start(const layout *, int page);
void draw_page(y2_program *, const layout *, const chapter *, book *b, int page);
void forget_pictures(void);          /* of the book before */
#endif
