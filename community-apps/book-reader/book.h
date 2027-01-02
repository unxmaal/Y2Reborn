/* A book as the pages see it, whatever its format. SPDX-License-Identifier: MIT
 *
 * A book is a row of parts (the files of an EPUB, the chapters of a text). A part is read into plain text with blocks;
 * a place in a book is a part and a byte in its text, so it stays right in every text size. */
#ifndef BOOK_H
#define BOOK_H
#include "y2program.h"

/* Marks inside the text. Every block begins without any. */
enum { BOLD_ON = 1, BOLD_OFF, ITALIC_ON, ITALIC_OFF, MARKS };
#define SOFT_HYPHEN 0xAD

typedef enum { TEXT, HEADING, RULE, PICTURE } block_kind;
typedef struct {
    uint32_t start, end;             /* in the part's text; of a picture: its name */
    uint8_t kind, level;             /* a heading's: 1 to 6 */
    uint8_t indent;                  /* steps to the right, for lists and quotes */
    bool centre, gap, item, as_is;   /* `gap`: some room above it; `item`: of a list or table; `as_is`: keeps its spaces */
} block;
typedef struct { uint32_t at, name; } anchor;            /* `name`: where it begins in `names` */

typedef struct {
    char *text, *names;
    block *blocks;
    anchor *anchors;
    size_t size, room, names_size, names_room;
    int count, block_room, anchor_count, anchor_room;
} chapter;
void chapter_free(chapter *);        /* and ready for the next one */

typedef struct { char *title; int part, depth; uint32_t at; char *anchor; } entry;       /* of the contents; `anchor` or NULL */
typedef struct { char *name; size_t size; } part;

typedef struct format format;
typedef struct book {
    y2_program *p;
    const format *format;
    int fd;
    char path[1024], title[192], author[192];
    part *parts;
    entry *contents;
    int count, part_room, entries, entry_room;
    void *own;                       /* the format's */
} book;

struct format {
    const char *const *endings;      /* with the dot, the last one NULL */
    bool names_itself;               /* title and author are in the file */
    const char *(*open)(book *);     /* NULL, or what is wrong in words */
    bool (*read)(book *, int part, chapter *);
    char *(*picture)(book *, const char *name, size_t *size);    /* its file, to free(), or NULL */
    char *(*cover)(book *, size_t *size);
    void (*close)(book *);
};
extern const format epub, whole;     /* epub.c; whole.c: a book in one document */

/* The guide that comes with the app, as a path. It lies in `assets`, where the store takes no .md. */
#define GUIDE "Welcome to Books.md"

const format *format_of(const char *name);               /* NULL: no book */
book *book_open(y2_program *, const char *path, const char **problem);
void book_close(book *);
void add_part(book *, const char *name, size_t size);
void add_entry(book *, const char *title, int part, uint32_t at, const char *anchor, int depth);
/* Where an entry begins, when its part is the one that was read. */
uint32_t entry_start(const entry *, const chapter *);
/* How far a place is, of 1000, and the place that is so far. */
int how_far(const book *, int part, uint32_t at, size_t part_size);
int part_at(const book *, int permille, float *inside);

/* tools.c */
void *must(void *);                  /* ends the app when there is no memory */
void *grown(void *list, int count, int *room, size_t one);           /* with room for one more */
char *copy_of(const char *from, size_t size);
void tidy(char *text);               /* spaces in one row become one, none at the ends, no control characters */
bool ends_with(const char *name, const char *ending);
/* `href` as it is meant in the file `base`: "text/a.html" and "../img/b.png" make "img/b.png". The part after # goes into
 * `anchor`, when it isn't NULL. False when it leads to the web or out of the book. */
bool resolve(const char *base, const char *href, char *out, size_t size, char *anchor, size_t anchor_size);
/* Text in any old encoding as UTF-8, with a 0 after it; frees `data`. `named`: what the file says, or "". */
char *to_utf8(char *data, size_t *size, const char *named);
int put_utf8(char *to, unsigned code);

/* unpack.c */
int inflate_raw(const char *from, size_t size, char *to, size_t room);          /* how many bytes, or -1 */
bool picture_size(const char *data, size_t size, int *w, int *h);
uint32_t *picture_fitted(const char *data, size_t size, int w, int h, bool crop);       /* on white; to free(), or NULL */
#endif
