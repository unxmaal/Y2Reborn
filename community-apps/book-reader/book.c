/* What all formats share: opening, the contents, and how far a place is. SPDX-License-Identifier: MIT */
#include "book.h"
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static const format *const formats[] = {&epub, &whole};      /* the next one: one file and one name here */
#define PARTS_MAX 20000
#define ENTRIES_MAX 5000

const format *format_of(const char *name) {
    for (size_t i = 0; i < sizeof(formats) / sizeof(*formats); i++)
        for (const char *const *e = formats[i]->endings; *e; e++) if (ends_with(name, *e)) return formats[i];
    return NULL;
}
static void name_after_file(book *b) {
    const char *file = strrchr(b->path, '/');
    snprintf(b->title, sizeof(b->title), "%.*s", (int)sizeof(b->title) - 1, file ? file + 1 : b->path);
    char *dot = strrchr(b->title, '.');
    if (dot && dot > b->title) *dot = 0;
    for (char *c = b->title; *c; c++) if (*c == '_') *c = ' ';
    if (ends_with(b->title, ".fb2")) b->title[strlen(b->title) - 4] = 0;
}
book *book_open(y2_program *p, const char *path, const char **problem) {
    book *b = must(calloc(1, sizeof(*b)));
    b->p = p;
    b->fd = -1;
    b->format = format_of(path);
    *problem = "This is no book the app can read.";
    if (b->format && (size_t)snprintf(b->path, sizeof(b->path), "%s", path) < sizeof(b->path)) {
        name_after_file(b);
        b->fd = strcmp(path, GUIDE) ? y2_open_file(p, path) : open("assets/welcome.txt", O_RDONLY | O_CLOEXEC);
        if (b->fd < 0) *problem = errno == ENOENT ? "The file isn’t there. Is the SD card in the player?" : strerror(errno);
        else *problem = b->format->open(b);
        tidy(b->title);
        tidy(b->author);
        if (!*problem && !b->count) *problem = "There is no text in this book.";
    }
    if (!*problem) return b;
    book_close(b);
    return NULL;
}
void book_close(book *b) {
    if (!b) return;
    if (b->format) b->format->close(b);
    if (b->fd >= 0) close(b->fd);
    for (int i = 0; i < b->count; i++) free(b->parts[i].name);
    for (int i = 0; i < b->entries; i++) { free(b->contents[i].title); free(b->contents[i].anchor); }
    free(b->parts);
    free(b->contents);
    free(b);
}
void add_part(book *b, const char *name, size_t size) {
    if (b->count >= PARTS_MAX) return;
    b->parts = grown(b->parts, b->count, &b->part_room, sizeof(*b->parts));
    b->parts[b->count++] = (part){.name = copy_of(name, strlen(name)), .size = size ? size : 1};
}
void add_entry(book *b, const char *title, int number, uint32_t at, const char *anchor, int depth) {
    if (b->entries >= ENTRIES_MAX || number < 0) return;
    b->contents = grown(b->contents, b->entries, &b->entry_room, sizeof(*b->contents));
    b->contents[b->entries++] = (entry){.title = copy_of(title, strlen(title)), .part = number, .at = at, .depth = depth,
                                        .anchor = anchor && *anchor ? copy_of(anchor, strlen(anchor)) : NULL};
}
uint32_t entry_start(const entry *e, const chapter *c) {
    if (!e->anchor) return e->at;
    for (int i = 0; i < c->anchor_count; i++) if (!strcmp(c->names + c->anchors[i].name, e->anchor)) return c->anchors[i].at;
    return 0;
}

int how_far(const book *b, int number, uint32_t at, size_t part_size) {
    double before = 0, all = 0;
    for (int i = 0; i < b->count; i++) {
        if (i < number) before += (double)b->parts[i].size;
        all += (double)b->parts[i].size;
    }
    double inside = part_size ? (double)at / (double)part_size : 0;
    return (int)((before + inside * (double)b->parts[number].size) * 1000 / all);
}
int part_at(const book *b, int permille, float *inside) {
    double all = 0;
    for (int i = 0; i < b->count; i++) all += (double)b->parts[i].size;
    double wanted = all * permille / 1000;
    for (int i = 0; i < b->count; i++) {
        double size = (double)b->parts[i].size;
        if (wanted < size || i == b->count - 1) { *inside = (float)(wanted / size > 1 ? 1 : wanted / size); return i; }
        wanted -= size;
    }
    return 0;
}
