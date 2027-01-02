/* HTML and XML: their pieces, and how they become a chapter. SPDX-License-Identifier: MIT */
#ifndef MARKUP_H
#define MARKUP_H
#include "book.h"

/* ---- Pieces ---- */

typedef struct { const char *at, *end; } markup;
typedef enum { ENDED, WORDS, OPENED, CLOSED } piece_kind;
typedef struct {
    piece_kind kind;
    bool empty;                      /* "<br/>" */
    char name[24];                   /* small letters, without what is before a ":" */
    const char *from, *to;           /* the text, or the attributes */
} piece;
bool next_piece(markup *, piece *);
/* An attribute's value, by its name without what is before a ":"; false when it isn't there. */
bool attribute(const piece *, const char *name, char *value, size_t size);
/* The character at `*at`, entities read. */
unsigned next_character(const char **at, const char *end);
/* The text up to the end of the element just opened, without what is inside < and >. */
void inner_text(markup *, const char *name, char *text, size_t size);

/* ---- Making a chapter ---- */

typedef struct {
    bool bold, italic, centre, hidden, as_is, raised, row;            /* `row`: of a table */
    uint8_t level, indent;           /* `level` of a heading, or 0 */
} manner;
typedef struct {
    chapter *c;
    manner now;
    bool open, bold, italic;         /* a block is begun, and what is switched on in it */
    bool space, gap, blank;          /* what comes before the next character or block */
    char bullet[8];                  /* before the next block */
} builder;
void put_text(builder *, const char *from, const char *to);          /* with entities */
void put_character(builder *, unsigned code);
void end_line(builder *);
void end_block(builder *);
void put_rule(builder *);
void put_picture(builder *, const char *name);
void put_anchor(builder *, const char *name);

/* ---- Styles: the few things of CSS that carry meaning ---- */

typedef struct { char name[40]; bool bold, italic, upright, light, centre, hidden, gap; } style;
typedef struct { style *all; int count, room; } styles;
void read_styles(styles *, const char *css, const char *end);

/* A document as a chapter. `base`: its name, for pictures. */
void read_document(chapter *, const char *data, size_t size, const char *base, const styles *);
#endif
