/* Books in one document: plain text, Markdown, HTML and FB2. The document is read once and cut into parts at its chapters.
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
 * SPDX-License-Identifier: MIT */
#include "markup.h"
#include "plain.h"
#include "zip.h"
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>

#define DOCUMENT_MAX (32u << 20)
#define PART_MAX (128u << 10)        /* a chapter longer than this is cut */

typedef struct {
    chapter all;
    int *first;                      /* the first block of each part */
    int first_room;
    char *data;                      /* FB2: kept for its pictures */
    size_t size;
    char cover[256];
} document;

/* ---- FB2 ---- */

static void read_author(book *b, markup *m) {
    char word[64], name[3][64] = {"", "", ""};
    piece got;
    while (next_piece(m, &got) && !(got.kind == CLOSED && !strcmp(got.name, "author"))) {
        int which = got.kind != OPENED ? -1 : !strcmp(got.name, "first-name") ? 0 : !strcmp(got.name, "middle-name") ? 1 : !strcmp(got.name, "last-name") ? 2 : -1;
        if (which < 0 || got.empty) continue;
        memcpy(word, got.name, sizeof(got.name));
        inner_text(m, word, name[which], sizeof(name[which]));
    }
    size_t used = strlen(b->author);
    snprintf(b->author + used, sizeof(b->author) - used, "%s%s %s %s", used ? ", " : "", name[0], name[1], name[2]);
}
static void describe(book *b, document *d) {
    piece got;
    bool titled = false;
    for (markup m = {d->data, d->data + d->size}; next_piece(&m, &got);) {
        if (got.kind == CLOSED && !strcmp(got.name, "title-info")) return;        /* what follows is about the file */
        if (got.kind != OPENED) continue;
        if (!strcmp(got.name, "author")) read_author(b, &m);
        if (!strcmp(got.name, "book-title") && !titled) { inner_text(&m, "book-title", b->title, sizeof(b->title)); titled = true; }
        if (!strcmp(got.name, "image") && attribute(&got, "href", d->cover, sizeof(d->cover)) && *d->cover == '#')
            memmove(d->cover, d->cover + 1, strlen(d->cover));
    }
}
static char *from_base64(const char *at, const char *end, size_t *size) {
    char *out = must(malloc((size_t)(end - at) / 4 * 3 + 4));
    unsigned held = 0;
    int bits = 0;
    *size = 0;
    for (; at < end; at++) {
        char c = *at;
        int value = c >= 'A' && c <= 'Z' ? c - 'A' : c >= 'a' && c <= 'z' ? c - 'a' + 26 : c >= '0' && c <= '9' ? c - '0' + 52 : c == '+' ? 62 : c == '/' ? 63 : -1;
        if (value < 0) continue;
        held = held << 6 | (unsigned)value;
        if ((bits += 6) >= 8) out[(*size)++] = (char)(held >> (bits -= 8));
    }
    return out;
}
static char *picture_inside(const document *d, const char *name, size_t *size) {
    char id[256];
    piece got;
    for (markup m = {d->data, d->data + d->size}; next_piece(&m, &got);)
        if (got.kind == OPENED && !strcmp(got.name, "binary") && attribute(&got, "id", id, sizeof(id)) && !strcmp(id, name) && next_piece(&m, &got))
            return from_base64(got.from, got.to, size);
    return NULL;
}

/* ---- Cutting it into parts ---- */

static void title_of(const chapter *c, const block *h, char *title, size_t size) {
    size_t used = strlen(title);
    if (used && used + 2 < size) title[used++] = ' ';
    for (uint32_t i = h->start; i < h->end && used + 1 < size; i++)
        if ((unsigned char)c->text[i] >= MARKS) title[used++] = c->text[i];
        else if (c->text[i] == '\n') title[used++] = ' ';
    while (used && (title[used - 1] & 0xC0) == 0x80 && used + 4 >= size) used--;          /* no half character at the end */
    title[used] = 0;
}
static void begin_part(book *b, document *d, int at) {
    if (b->count && d->first[b->count - 1] == at) return;
    d->first = grown(d->first, b->count + 1, &d->first_room, sizeof(*d->first));
    d->first[b->count] = at;
    add_part(b, "", 1);
}
static uint32_t part_start(const document *d, int number) { return number ? d->all.blocks[d->first[number]].start : 0; }
static void cut(book *b, document *d) {
    const chapter *c = &d->all;
    int top = 7;                     /* the highest heading that comes more than once makes the chapters */
    for (int level = 1, found; level < 7 && top == 7; level++) {
        found = 0;
        for (int i = 0; i < c->count; i++) found += c->blocks[i].kind == HEADING && c->blocks[i].level == level;
        if (found > 1) top = level;
    }
    for (int i = 0; i < c->count; i++) {
        const block *at = &c->blocks[i];
        bool heading = at->kind == HEADING, follows = i && c->blocks[i - 1].kind == HEADING;
        if (!i || (heading && !follows && at->level <= top) || at->start - part_start(d, b->count - 1) > PART_MAX) begin_part(b, d, i);
        if (!heading || at->level > top + 2 || (follows && c->blocks[i - 1].level == at->level)) continue;
        char title[256] = "";
        for (int j = i; j < c->count && c->blocks[j].kind == HEADING && c->blocks[j].level == at->level; j++) title_of(c, &c->blocks[j], title, sizeof(title));
        add_entry(b, title, b->count - 1, at->start - part_start(d, b->count - 1), NULL, at->level > top ? at->level - top : 0);
    }
    for (int i = 0; i < b->count; i++) b->parts[i].size = (i + 1 < b->count ? part_start(d, i + 1) : c->size) - part_start(d, i) + 1;
}

/* ---- The format ---- */

static char *read_all(book *b, size_t *size) {
    if (!ends_with(b->path, ".zip") && !ends_with(b->path, ".fbz")) {
        int fd = b->fd;
        b->fd = -1;                  /* y2_read() closes it */
        return y2_read(fd, size);
    }
    zip z;
    char *data = NULL;
    if (!zip_open(&z, b->fd)) { errno = EINVAL; return NULL; }
    for (int i = 0; i < z.count && !data; i++) if (ends_with(z.files[i].name, ".fb2")) data = zip_read(&z, &z.files[i], DOCUMENT_MAX, size);
    zip_close(&z);
    errno = EINVAL;
    return data;
}
/* <?xml encoding="…"?> or <meta charset=…>, in the first lines. */
static void encoding_of(const char *data, size_t size, char *name, size_t room) {
    size_t used = 0;
    *name = 0;
    for (size_t i = 0; i + 10 < size && i < 1500 && !used; i++) {
        size_t length = !strncasecmp(data + i, "encoding", 8) ? 8 : !strncasecmp(data + i, "charset", 7) ? 7 : 0;
        for (size_t at = i + length; length && at < size && used + 1 < room; at++) {
            if (strchr("=\"' ", data[at])) { if (used) break; continue; }
            if (strchr(";>?", data[at])) break;
            name[used++] = data[at];
        }
    }
    name[used] = 0;
}
static const char *open_document(book *b) {
    document *d = b->own = must(calloc(1, sizeof(*d)));
    size_t size;
    char *data = read_all(b, &size), named[40];
    if (!data) return errno == EFBIG ? "The book is too large: over 32 MB of text." : "The file is damaged. Copy it to the player again.";
    bool html = ends_with(b->path, ".html") || ends_with(b->path, ".htm") || ends_with(b->path, ".xhtml");
    bool plain = ends_with(b->path, ".txt"), markdown = ends_with(b->path, ".md") || ends_with(b->path, ".markdown");
    encoding_of(data, size, named, sizeof(named));
    data = to_utf8(data, &size, plain || markdown ? "" : named);
    for (char *c = data; *c; c++) if (*c == '\r') *c = c[1] == '\n' ? ' ' : '\n';
    if (plain) read_plain(&d->all, data, size);
    else if (markdown) read_markdown(&d->all, data, size, b->path);
    else read_document(&d->all, data, size, b->path, NULL);
    if (html) {
        piece got;
        for (markup m = {data, data + size}; next_piece(&m, &got) && strcmp(got.name, "body");)
            if (got.kind == OPENED && !strcmp(got.name, "title")) {
                char title[sizeof(b->title)];
                inner_text(&m, "title", title, sizeof(title));
                if (*title) memcpy(b->title, title, sizeof(title));
                break;
            }
    }
    if (html || plain || markdown) free(data);
    else { d->data = data; d->size = size; describe(b, d); }
    cut(b, d);
    return NULL;
}
static bool read_part(book *b, int number, chapter *c) {
    const document *d = b->own;
    int from = d->first[number], to = number + 1 < b->count ? d->first[number + 1] : d->all.count;
    uint32_t start = part_start(d, number), end = number + 1 < b->count ? part_start(d, number + 1) : (uint32_t)d->all.size;
    c->text = copy_of(d->all.text + start, end - start);
    c->size = end - start;
    c->room = c->size + 1;
    c->block_room = c->count = to - from;
    c->blocks = must(malloc((size_t)c->count * sizeof(*c->blocks) + 1));
    for (int i = 0; i < c->count; i++) {
        c->blocks[i] = d->all.blocks[from + i];
        c->blocks[i].start -= start;
        c->blocks[i].end -= start;
    }
    return true;
}
static char *read_picture(book *b, const char *name, size_t *size) {
    const document *d = b->own;
    return d->data ? picture_inside(d, name, size) : y2_read(y2_open_file(b->p, name), size);
}
static char *read_cover(book *b, size_t *size) {
    const document *d = b->own;
    return *d->cover ? read_picture(b, d->cover, size) : NULL;
}
static void close_document(book *b) {
    document *d = b->own;
    if (!d) return;
    chapter_free(&d->all);
    free(d->first);
    free(d->data);
    free(d);
}
static const char *const endings[] = {".txt", ".md", ".markdown", ".html", ".htm", ".xhtml", ".fb2", ".fb2.zip", ".fbz", NULL};
const format whole = {.endings = endings, .open = open_document, .read = read_part, .picture = read_picture, .cover = read_cover, .close = close_document};
