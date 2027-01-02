/* EPUB 2 and 3: a ZIP archive with HTML files, a list of them, and contents. SPDX-License-Identifier: MIT */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "markup.h"
#include "zip.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define TEXT_MAX (16u << 20)
#define PICTURE_MAX (32u << 20)

typedef struct { char id[128], name[1024]; bool document, contents, sheet; } item;
typedef struct {
    zip z;
    item *items;
    int count, room;
    char cover[1024], ncx[1024], nav[1024];
    bool titled;
    styles css;
} archive;

static char *read_file(const archive *a, const char *name, size_t *size) {
    char *data = zip_read(&a->z, zip_find(&a->z, name), TEXT_MAX, size);
    return data ? to_utf8(data, size, "") : NULL;
}

/* Two ways of hiding fonts are no protection of the book; anything else is. */
static bool locked(const archive *a) {
    size_t size;
    char *data = read_file(a, "META-INF/encryption.xml", &size), way[160];
    bool found = false;
    piece got;
    for (markup m = {data, data + size}; data && !found && next_piece(&m, &got);)
        if (got.kind == OPENED && !strcmp(got.name, "encryptionmethod") && attribute(&got, "Algorithm", way, sizeof(way)))
            found = !strstr(way, "idpf.org/2008/embedding") && !strstr(way, "ns.adobe.com/pdf/enc#RC");
    free(data);
    return found;
}

/* ---- The package: what is in the book and in which order ---- */

static item *find_item(const archive *a, const char *id) {
    for (int i = 0; i < a->count; i++) if (!strcmp(a->items[i].id, id)) return &a->items[i];
    return NULL;
}
static void read_item(archive *a, const char *package, const piece *tag) {
    char link[1024], kind[128], use[128];
    a->items = grown(a->items, a->count, &a->room, sizeof(*a->items));
    item *i = &a->items[a->count];
    *i = (item){0};
    if (!attribute(tag, "id", i->id, sizeof(i->id)) || !attribute(tag, "href", link, sizeof(link)) ||
        !resolve(package, link, i->name, sizeof(i->name), NULL, 0)) return;
    attribute(tag, "media-type", kind, sizeof(kind));
    attribute(tag, "properties", use, sizeof(use));
    i->document = strstr(kind, "html") || strstr(kind, "dtbook") || strstr(kind, "svg") || ends_with(i->name, ".html") || ends_with(i->name, ".xhtml");
    i->sheet = strstr(kind, "css") != NULL;
    if (strstr(use, "cover-image")) snprintf(a->cover, sizeof(a->cover), "%s", i->name);
    if (strstr(use, "nav")) snprintf(a->nav, sizeof(a->nav), "%s", i->name);
    if (strstr(kind, "dtbncx")) snprintf(a->ncx, sizeof(a->ncx), "%s", i->name);
    a->count++;
}
static void read_package(book *b, archive *a, const char *package, const char *data, size_t size) {
    char cover[128] = "", id[128], word[192];
    piece got;
    for (markup m = {data, data + size}; next_piece(&m, &got);) {
        if (got.kind != OPENED) continue;
        if (!strcmp(got.name, "title")) {
            inner_text(&m, "title", word, sizeof(word));
            if (*word && !a->titled) { snprintf(b->title, sizeof(b->title), "%s", word); a->titled = true; }
        } else if (!strcmp(got.name, "creator")) {
            inner_text(&m, "creator", word, sizeof(word));
            size_t used = strlen(b->author);
            if (*word) snprintf(b->author + used, sizeof(b->author) - used, "%s%s", used ? ", " : "", word);
        } else if (!strcmp(got.name, "meta")) {
            if (attribute(&got, "name", word, sizeof(word)) && !strcmp(word, "cover")) attribute(&got, "content", cover, sizeof(cover));
        } else if (!strcmp(got.name, "item")) read_item(a, package, &got);
        else if (!strcmp(got.name, "itemref") && attribute(&got, "idref", id, sizeof(id))) {
            const item *i = find_item(a, id);
            const zip_file *f = i && i->document ? zip_find(&a->z, i->name) : NULL;
            if (f) add_part(b, i->name, f->size);
        }
    }
    const item *i = *cover && !*a->cover ? find_item(a, cover) : NULL;
    if (i && !i->document) snprintf(a->cover, sizeof(a->cover), "%s", i->name);
    for (int n = 0; n < a->count && !*a->cover; n++)          /* not named, but there */
        if (strcasestr(a->items[n].id, "cover") && !a->items[n].document && !a->items[n].sheet) snprintf(a->cover, sizeof(a->cover), "%s", a->items[n].name);
}

/* ---- Contents ---- */

static int part_named(const book *b, const char *name) {
    for (int i = 0; i < b->count; i++) if (!strcmp(b->parts[i].name, name)) return i;
    return -1;
}
static void link_entry(book *b, const char *base, const char *link, const char *title, int depth) {
    char name[1024], anchor[256];
    if (*title && resolve(base, link, name, sizeof(name), anchor, sizeof(anchor))) add_entry(b, title, part_named(b, name), 0, anchor, depth);
}
static void read_nav(book *b, const char *base, const char *data, size_t size) {
    char link[1024], title[256], kind[64];
    int depth = -1;
    bool inside = false;
    piece got;
    for (markup m = {data, data + size}; next_piece(&m, &got);) {
        if (got.kind == OPENED && !strcmp(got.name, "nav")) { attribute(&got, "type", kind, sizeof(kind)); inside = !strcmp(kind, "toc"); depth = -1; }
        if (got.kind == CLOSED && !strcmp(got.name, "nav")) inside = false;
        if (!inside) continue;
        if (!strcmp(got.name, "ol")) depth += got.kind == OPENED ? 1 : -1;
        if (got.kind != OPENED || strcmp(got.name, "a") || !attribute(&got, "href", link, sizeof(link))) continue;
        inner_text(&m, "a", title, sizeof(title));
        link_entry(b, base, link, title, depth);
    }
}
static void read_ncx(book *b, const char *base, const char *data, size_t size) {
    char link[1024], title[256] = "";
    int depth = -1;
    piece got;
    for (markup m = {data, data + size}; next_piece(&m, &got);) {
        if (!strcmp(got.name, "navpoint")) { depth += got.kind == OPENED ? 1 : -1; *title = 0; }
        if (got.kind != OPENED || depth < 0) continue;
        if (!strcmp(got.name, "text")) inner_text(&m, "text", title, sizeof(title));
        if (!strcmp(got.name, "content") && attribute(&got, "src", link, sizeof(link))) link_entry(b, base, link, title, depth);
    }
}
static void read_contents(book *b, const archive *a) {
    size_t size;
    char *data = *a->nav ? read_file(a, a->nav, &size) : NULL;
    if (data) read_nav(b, a->nav, data, size);
    free(data);
    data = !b->entries && *a->ncx ? read_file(a, a->ncx, &size) : NULL;
    if (data) read_ncx(b, a->ncx, data, size);
    free(data);
}

/* ---- The format ---- */

static const char *open_epub(book *b) {
    archive *a = b->own = must(calloc(1, sizeof(*a)));
    char link[1024] = "", package[1024];
    size_t size;
    piece got;
    if (!zip_open(&a->z, b->fd)) return "The file is damaged. Copy it to the player again.";
    char *data = read_file(a, "META-INF/container.xml", &size);
    for (markup m = {data, data + size}; data && !*link && next_piece(&m, &got);)
        if (got.kind == OPENED && !strcmp(got.name, "rootfile")) attribute(&got, "full-path", link, sizeof(link));
    free(data);
    if (locked(a)) return "This book is copy protected (DRM). Only the shop’s own app can open it.";
    data = resolve("", link, package, sizeof(package), NULL, 0) ? read_file(a, package, &size) : NULL;
    if (!data) return "The file is damaged, or it is no EPUB.";
    read_package(b, a, package, data, size);
    free(data);
    read_contents(b, a);
    return NULL;
}
static void read_sheets(archive *a) {
    for (int i = 0; i < a->count; i++) {
        size_t size;
        char *data = a->items[i].sheet ? read_file(a, a->items[i].name, &size) : NULL;
        if (data) read_styles(&a->css, data, data + size);
        free(data);
    }
}
static bool read_part(book *b, int number, chapter *c) {
    archive *a = b->own;
    size_t size;
    const char *name = b->parts[number].name;
    if (!a->css.room) { read_sheets(a); a->css.all = grown(a->css.all, a->css.count, &a->css.room, sizeof(*a->css.all)); }
    char *data = read_file(a, name, &size);
    if (!data) return false;
    read_document(c, data, size, name, &a->css);
    free(data);
    return true;
}
static char *read_picture(book *b, const char *name, size_t *size) {
    const archive *a = b->own;
    return zip_read(&a->z, zip_find(&a->z, name), PICTURE_MAX, size);
}
static char *read_cover(book *b, size_t *size) {
    const archive *a = b->own;
    return *a->cover ? read_picture(b, a->cover, size) : NULL;
}
static void close_epub(book *b) {
    archive *a = b->own;
    if (!a) return;
    zip_close(&a->z);
    free(a->items);
    free(a->css.all);
    free(a);
}
static const char *const endings[] = {".epub", NULL};
const format epub = {.endings = endings, .names_itself = true, .open = open_epub, .read = read_part, .picture = read_picture, .cover = read_cover, .close = close_epub};
