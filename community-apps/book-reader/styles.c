/* Of a book's CSS only what changes the meaning is read: bold, italic, centred, hidden and a gap above, for classes. Sizes,
 * colours and fonts are the reader's choice, not the book's. SPDX-License-Identifier: MIT */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "markup.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>

#define STYLES_MAX 4000

static bool has(const char *from, const char *end, const char *what) {
    size_t length = strlen(what);
    for (; from + length <= end; from++) if (!strncasecmp(from, what, length)) return true;
    return false;
}
static bool large(const char *value) {
    char *unit;
    double many = strtod(value, &unit);
    return many >= (!strncmp(unit, "px", 2) || !strncmp(unit, "pt", 2) ? 10 : !strncmp(unit, "%", 1) ? 3 : 1);
}
/* One "name: value". */
static void declare(style *s, const char *from, const char *end) {
    char line[160];
    while (from < end && (unsigned char)*from <= ' ') from++;
    snprintf(line, sizeof(line), "%.*s", (int)(end - from < 159 ? end - from : 159), from);
    char *value = strchr(line, ':');
    if (!value) return;
    const char *last = line + strlen(line);
    for (*value++ = 0; *value == ' ';) value++;
    if (!strncasecmp(line, "font-weight", 11)) {
        s->bold = has(value, last, "bold") || atoi(value) >= 600;
        s->light = !s->bold;
    } else if (!strncasecmp(line, "font-style", 10)) {
        s->italic = has(value, last, "italic") || has(value, last, "oblique");
        s->upright = !s->italic;
    } else if (!strncasecmp(line, "text-align", 10)) s->centre = has(value, last, "center");
    else if (!strncasecmp(line, "display", 7)) s->hidden = has(value, last, "none");
    else if (!strncasecmp(line, "margin-top", 10) || !strncasecmp(line, "margin", 7)) s->gap = large(value);
}
static void add(styles *all, const char *name, size_t length, const style *what) {
    if (!length || length >= sizeof(what->name) || all->count >= STYLES_MAX) return;
    all->all = grown(all->all, all->count, &all->room, sizeof(*all->all));
    style *s = &all->all[all->count++];
    *s = *what;
    memcpy(s->name, name, length);
    s->name[length] = 0;
}
/* Classes alone: ".name" and "p.name". What depends on where an element stands is left out. */
static void select_for(styles *all, const char *from, const char *end, const style *what) {
    while (from < end) {
        const char *to = memchr(from, ',', (size_t)(end - from));
        if (!to) to = end;
        const char *a = from, *b = to;
        while (a < b && (unsigned char)*a <= ' ') a++;
        while (b > a && (unsigned char)b[-1] <= ' ') b--;
        const char *dot = memchr(a, '.', (size_t)(b - a));
        bool plain = dot != NULL;
        for (const char *c = a; plain && c < b; c++) plain = !strchr(" >+~:[#*", *c) && (c <= dot || *c != '.');
        if (plain) add(all, dot + 1, (size_t)(b - dot) - 1, what);
        from = to + 1;
    }
}
void read_styles(styles *all, const char *css, const char *end) {
    const char *from = css;          /* of the selector */
    for (const char *at = css; at < end; at++) {
        if (*at == '/' && end - at > 3 && at[1] == '*') {
            const char *to = memmem(at + 2, (size_t)(end - at) - 2, "*/", 2);
            if (!to) return;
            from = (at = to + 1) + 1;
        } else if (*at == ';' || *at == '}') from = at + 1;
        else if (*at == '{') {
            const char *stop = at + 1;
            while (stop < end && *stop != '}' && *stop != '{') stop++;
            if (stop == end || *stop == '{') { from = at + 1; continue; }        /* "@media { …": go on inside */
            style what = {0};
            for (const char *d = at + 1; d < stop;) {
                const char *to = memchr(d, ';', (size_t)(stop - d));
                declare(&what, d, to ? to : stop);
                d = to ? to + 1 : stop;
            }
            select_for(all, from, at, &what);
            from = (at = stop) + 1;
        }
    }
}
