/* Choosing playlists, artists and albums of a server. SPDX-License-Identifier: MIT */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "app.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static const char *const titles[GROUPS] = {"Playlists", "Artists", "Albums"};

bool next_chosen(const char **at, group *g, entry *one) {
    while (**at) {
        const char *line = *at, *end = strchrnul(line, '\n'), *id = memchr(line, '\t', (size_t)(end - line));
        const char *name = id ? memchr(id + 1, '\t', (size_t)(end - id - 1)) : NULL;
        *at = *end ? end + 1 : end;
        if (!name || *line < '0' || *line >= '0' + GROUPS) continue;
        *g = (group)(*line - '0');
        snprintf(one->id, sizeof(one->id), "%.*s", (int)(name - id - 1), id + 1);
        snprintf(one->name, sizeof(one->name), "%.*s", (int)(end - name - 1), name + 1);
        return true;
    }
    return false;
}
static char *line_of(const server *s, group g, const char *id) {
    char start[140];
    int size = snprintf(start, sizeof(start), "%d\t%s\t", (int)g, id);
    for (char *at = s->chosen; at && *at; at = strchr(at, '\n') ? strchr(at, '\n') + 1 : NULL)
        if (!strncmp(at, start, (size_t)size)) return at;
    return NULL;
}
bool is_chosen(const server *s, group g, const char *id) { return line_of(s, g, id); }
int chosen_count(const server *s, group wanted) {
    int count = 0;
    group g;
    entry one;
    for (const char *at = s->chosen; next_chosen(&at, &g, &one);) count += g == wanted;
    return count;
}
static void toggle(server *s, group g, const entry *one) {
    char *at = line_of(s, g, one->id), *more = NULL, name[200];
    if (at) {
        char *end = strchrnul(at, '\n');
        end += *end == '\n';
        memmove(at, end, strlen(end) + 1);
        return;
    }
    snprintf(name, sizeof(name), "%s", one->name);
    for (char *c = name; *c; c++) if ((unsigned char)*c < 32) *c = ' ';
    if (asprintf(&more, "%s%d\t%s\t%s\n", s->chosen, (int)g, one->id, name) > 0) { free(s->chosen); s->chosen = more; }
}

/* What the page shows: first what is chosen, then what the server has. */
typedef struct {
    entries rows;
    int asked;                       /* how many the server told of */
    bool more;
    char search[80];
} choice;

static bool shown(const choice *c, const char *id) {
    for (int i = 0; i < c->rows.count; i++) if (!strcmp(c->rows.all[i].id, id)) return true;
    return false;
}
static const char *begin(choice *c, const server *s, group wanted) {
    group g;
    entry one;
    c->rows.count = 0; c->asked = 0; c->more = true;
    if (*c->search) return NULL;
    if (wanted == PLAYLISTS && !entries_add(&c->rows, FAVORITES, "Favorites")) return NO_MEMORY;
    for (const char *at = s->chosen; next_chosen(&at, &g, &one);)
        if (g == wanted && !shown(c, one.id) && !entries_add(&c->rows, one.id, one.name)) return NO_MEMORY;
    return NULL;
}
static const char *get_more(app *a, const server *s, group g, choice *c) {
    entry *found = NULL;
    int count = 0, before = c->rows.count;
    y2_working(a->p, "Loading…", -1);
    const char *problem = s->kind->list(a->p, &s->at, g, c->search, c->asked, &found, &count, &c->more);
    for (int i = 0; i < count && !problem; i++) {
        /* Only what was chosen can be there twice. */
        bool twice = is_chosen(s, g, found[i].id) && shown(c, found[i].id);
        if (!twice && !entries_add(&c->rows, found[i].id, found[i].name)) problem = NO_MEMORY;
    }
    c->asked += count;
    c->more = c->more && (count || before != c->rows.count);
    free(found);
    return problem;
}
/* The rows with Search before and More after them: what was chosen of them, as y2_menu(). */
static int show(app *a, const server *s, group g, const choice *c, int start) {
    int count = c->rows.count + 1 + c->more;
    y2_item *items = calloc((size_t)count, sizeof(*items));
    if (!items) return Y2_WENT_BACK;
    items[0] = (y2_item){.label = "Search", .note = *c->search ? c->search : NULL};
    for (int i = 0; i < c->rows.count; i++)
        items[i + 1] = (y2_item){.label = c->rows.all[i].name, .note = is_chosen(s, g, c->rows.all[i].id) ? "On" : "Off"};
    if (c->more) items[count - 1] = (y2_item){.label = "Show more…", .note = NULL};
    int row = y2_menu(a->p, titles[g], items, count, start);
    free(items);
    return row;
}
void choose_page(app *a, server *s, group g) {
    choice c = {0};
    const char *problem = begin(&c, s, g);
    if (!problem) problem = get_more(a, s, g, &c);
    for (int row = c.rows.count ? 1 : 0; !problem;) {
        row = show(a, s, g, &c, row);
        if (!answered(a, row)) break;
        if (row > c.rows.count) problem = get_more(a, s, g, &c);
        else if (row) { toggle(s, g, &c.rows.all[row - 1]); save_chosen(a, s); }
        else if (answered(a, y2_enter_text(a->p, "Search", c.search, sizeof(c.search)))) {
            problem = begin(&c, s, g);
            if (!problem) problem = get_more(a, s, g, &c);
            row = c.rows.count ? 1 : 0;
        }
        if (a->end) break;
    }
    if (problem && !a->end) say(a, titles[g], problem);
    free(c.rows.all);
}
