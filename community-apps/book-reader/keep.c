/* What is saved: the books with their places, the bookmarks, and how text looks. One line each, tabs between.
 * SPDX-License-Identifier: MIT */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "app.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <unistd.h>

enum { BOOKS_MAX = 3000, MARKS_MAX = 2000, DEEPEST = 6, FIELDS = 9 };

/* ---- Lines and fields ---- */

static int fields_of(char *line, char *field[FIELDS]) {
    int count = 0;
    while (line && count < FIELDS) field[count++] = strsep(&line, "\t");
    return count;
}
static int number(const char *text, int most) { long n = strtol(text, NULL, 10); return n < 0 ? 0 : n > most ? most : (int)n; }
static uint32_t place(const char *text) { return (uint32_t)strtoul(text, NULL, 10); }
static int find(const shelf *s, const char *path) {
    for (int i = 0; i < s->count; i++) if (!strcmp(s->all[i].path, path)) return i;
    return -1;
}
int record_of(shelf *s, const char *path) {
    int which = find(s, path);
    if (which >= 0) return which;
    if (strlen(path) >= sizeof(s->all->path) || strpbrk(path, "\t\n") || s->count >= BOOKS_MAX) return -1;
    s->all = grown(s->all, s->count, &s->room, sizeof(*s->all));
    record *r = &s->all[s->count];
    *r = (record){0};
    snprintf(r->path, sizeof(r->path), "%s", path);
    const char *name = strrchr(path, '/');
    snprintf(r->title, sizeof(r->title), "%.*s", (int)sizeof(r->title) - 1, name ? name + 1 : path);
    char *dot = strrchr(r->title, '.');
    if (dot && dot > r->title) *dot = 0;
    for (char *c = r->title; *c; c++) if (*c == '_') *c = ' ';
    return s->count++;
}

/* ---- Loading ---- */

static void read_record(shelf *s, char *line) {
    char *f[FIELDS];
    if (fields_of(line, f) < 9) return;
    int which = record_of(s, f[0]);
    if (which < 0) return;
    record *r = &s->all[which];
    snprintf(r->title, sizeof(r->title), "%s", f[1]);
    snprintf(r->author, sizeof(r->author), "%s", f[2]);
    r->part = number(f[3], 1 << 20);
    r->at = place(f[4]);
    r->permille = number(f[5], 1000);
    r->order = number(f[6], 1 << 30);
    r->finished = *f[7] == '1';
    r->known = *f[8] == '1';
}
static void read_mark(shelf *s, char *line) {
    char *f[FIELDS];
    if (fields_of(line, f) < 5 || s->mark_count >= MARKS_MAX) return;
    int which = find(s, f[0]);
    if (which < 0) return;
    s->marks = grown(s->marks, s->mark_count, &s->mark_room, sizeof(*s->marks));
    bookmark *m = &s->marks[s->mark_count++];
    *m = (bookmark){.book = which, .part = number(f[1], 1 << 20), .at = place(f[2]), .permille = number(f[3], 1000)};
    snprintf(m->words, sizeof(m->words), "%s", f[4]);
}
static void each_line(shelf *s, const char *name, void (*read)(shelf *, char *line)) {
    char *data = y2_load(s->p, name, NULL);
    for (char *rest = data, *line; (line = strsep(&rest, "\n"));) if (*line) read(s, line);
    free(data);
}
static void read_taste(shelf *s, char *line) {
    char *f[FIELDS];
    if (fields_of(line, f) < 4) return;
    s->as = (taste){number(f[0], SIZES - 1), number(f[1], FAMILIES - 1), number(f[2], SPACINGS - 1), number(f[3], PAPERS - 1)};
}
void load_shelf(shelf *s) {
    s->as = (taste){.size = 1, .spacing = 1};
    each_line(s, "look", read_taste);
    each_line(s, "books", read_record);
    each_line(s, "marks", read_mark);
}

/* ---- Saving ---- */

static void save(const shelf *s, const char *name, char *data, size_t size) {
    if (y2_save(s->p, name, data, size)) perror(name);
    free(data);
}
void save_taste(const shelf *s) {
    char line[40];
    int size = snprintf(line, sizeof(line), "%d\t%d\t%d\t%d\n", s->as.size, s->as.family, s->as.spacing, s->as.paper);
    if (y2_save(s->p, "look", line, (size_t)size)) perror("look");
}
void save_books(const shelf *s) {
    char *data = NULL;
    size_t size = 0;
    FILE *out = must(open_memstream(&data, &size));
    for (const record *r = s->all; r < s->all + s->count; r++)
        fprintf(out, "%s\t%s\t%s\t%d\t%u\t%d\t%d\t%d\t%d\n", r->path, r->title, r->author, r->part, r->at, r->permille, r->order, r->finished, r->known);
    fclose(out);
    save(s, "books", data, size);
}
void save_marks(const shelf *s) {
    char *data = NULL;
    size_t size = 0;
    FILE *out = must(open_memstream(&data, &size));
    for (const bookmark *m = s->marks; m < s->marks + s->mark_count; m++)
        fprintf(out, "%s\t%d\t%u\t%d\t%s\n", s->all[m->book].path, m->part, m->at, m->permille, m->words);
    fclose(out);
    save(s, "marks", data, size);
}

/* ---- Looking for books ---- */

static const char *file_name(const char *path) { const char *slash = strrchr(path, '/'); return slash ? slash + 1 : path; }
static void look_in(shelf *s, const char *folder, int deep) {
    y2_entry *found;
    int count = y2_list(s->p, folder, &found);
    for (int i = 0; i < count; i++) {
        char path[1024];
        if ((size_t)snprintf(path, sizeof(path), "%s/%s", folder, found[i].name) >= sizeof(path)) continue;
        if (found[i].folder) { if (deep < DEEPEST) look_in(s, path, deep + 1); continue; }
        int which = format_of(path) ? record_of(s, path) : -1;
        if (which >= 0) s->all[which].there = true;
    }
    if (count >= 0) free(found);
}
/* A book that was moved keeps its place: a new one takes over from one of the same name that is gone. */
static void follow_moved(shelf *s) {
    for (record *now = s->all; now < s->all + s->count; now++) {
        if (!now->there || now->order) continue;
        for (record *was = s->all; was < s->all + s->count; was++) {
            if (was->there || !was->order || strcmp(file_name(was->path), file_name(now->path))) continue;
            char path[sizeof(now->path)];
            memcpy(path, now->path, sizeof(path));
            *now = *was;
            memcpy(now->path, path, sizeof(path));
            now->there = true;
            was->order = 0;
            for (int i = 0; i < s->mark_count; i++) if (s->marks[i].book == (int)(was - s->all)) s->marks[i].book = (int)(now - s->all);
            break;
        }
    }
}
void learn(shelf *s, int which, const book *b) {
    record *r = &s->all[which];
    memcpy(r->title, b->title, sizeof(r->title));
    memcpy(r->author, b->author, sizeof(r->author));
    r->known = true;
}
/* Until it was read to its end, or while there is nothing else. */
static void offer_guide(shelf *s) {
    int guide = record_of(s, GUIDE);
    bool others = false;
    for (int i = 0; i < s->count; i++) others |= i != guide && s->all[i].there;
    if (guide >= 0) s->all[guide].there = !others || !s->all[guide].finished;
}
/* False when the owner doesn't want to wait, or the app has to end. */
static bool go_on(shelf *s) {
    for (y2_event e; (e = y2_wait(s->p, 0)).kind != Y2_NOTHING;) {
        if (e.kind == Y2_END) { s->end = true; return false; }
        if (e.kind == Y2_RELEASED && e.button == Y2_BACK) return false;
    }
    return true;
}
void look_for_books(shelf *s) {
    static const char *const storages[] = {"internal", "sd"};
    for (int i = 0; i < s->count; i++) s->all[i].there = false;
    for (int i = 0; i < 2; i++) {
        y2_entry *found;
        int count = y2_list(s->p, storages[i], &found);
        for (int n = 0; n < count; n++) {
            char folder[300];
            snprintf(folder, sizeof(folder), "%s/%s", storages[i], found[n].name);
            if (found[n].folder && (!strcasecmp(found[n].name, "books") || !strcasecmp(found[n].name, "ebooks"))) look_in(s, folder, 0);
        }
        if (count >= 0) free(found);
    }
    for (int i = 0; i < s->count; i++) {         /* opened from another folder */
        int fd = s->all[i].there || !s->all[i].order ? -1 : y2_open_file(s->p, s->all[i].path);
        if (fd >= 0) { s->all[i].there = true; close(fd); }
    }
    follow_moved(s);
    offer_guide(s);
    int left = 0, done = 0;
    for (int i = 0; i < s->count; i++) left += s->all[i].there && !s->all[i].known && format_of(s->all[i].path)->names_itself;
    for (int i = 0; i < s->count && done < left; i++) {
        if (!s->all[i].there || s->all[i].known || !format_of(s->all[i].path)->names_itself) continue;
        if (left > 5 && done % 5 == 0) y2_working(s->p, "Looking at New Books", done * 100 / left);
        if (!go_on(s)) break;
        const char *problem;
        book *b = book_open(s->p, s->all[i].path, &problem);
        if (b) learn(s, i, b);
        s->all[i].known = true;      /* a damaged one isn't tried each time */
        book_close(b);
        done++;
    }
    if (done) save_books(s);
}
