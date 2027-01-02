/* Plain text and Markdown as chapters. SPDX-License-Identifier: MIT */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "plain.h"
#include "markup.h"
#include <ctype.h>
#include <stdio.h>
#include <string.h>
#include <strings.h>

static const char *line_end(const char *at, const char *end) { const char *to = memchr(at, '\n', (size_t)(end - at)); return to ? to : end; }
static const char *shorter(const char *at, const char *to) {       /* without spaces at its end */
    while (to > at && (unsigned char)to[-1] <= ' ') to--;
    return to;
}
static void put_plain(builder *b, const char *at, const char *end) {        /* an "&" is an "&" */
    while (at < end) {
        if (*at == '&') { put_character(b, '&'); at++; }
        else put_character(b, next_character(&at, end));
    }
}

/* ---- Plain text ---- */

/* Old texts break their lines at about 70 characters and leave a line empty between paragraphs. */
static bool is_wrapped(const char *data, const char *end) {
    int lines = 0, empty = 0, longer = 0;
    for (const char *at = data; at < end && lines < 5000; lines++) {
        const char *to = line_end(at, end);
        if (shorter(at, to) == at) empty++;
        if (to - at > 100) longer++;
        at = to + 1;
    }
    return empty * 50 > lines && longer * 20 < lines;
}
static bool is_heading(const char *at, const char *to) {
    static const char *const words[] = {"chapter", "kapitel", "part", "teil", "book", "buch", "chapitre", "capítulo", "capitolo", "глава", "часть",
                                        "prologue", "prolog", "epilogue", "epilog"};
    if (to - at > 60 || to == at || strchr(".,;", to[-1])) return false;
    for (size_t i = 0; i < sizeof(words) / sizeof(*words); i++) {
        size_t length = strlen(words[i]);
        if ((size_t)(to - at) >= length && !strncasecmp(at, words[i], length) && (at + length == to || strchr(" .:", at[length]))) return true;
    }
    return false;
}
void read_plain(chapter *c, const char *data, size_t size) {
    const char *end = data + size;
    builder b = {.c = c};
    bool wrapped = is_wrapped(data, end), alone = true;        /* `alone`: the line before is empty */
    for (const char *at = data, *next; at < end; at = next) {
        const char *to = line_end(at, end), *from = at;
        next = to + 1;
        to = shorter(at, to);
        while (from < to && (*from == ' ' || *from == '\t')) from++;
        if (from == to) { end_block(&b); if (!wrapped || alone) b.gap = true; alone = true; continue; }
        bool followed = next < end && shorter(next, line_end(next, end)) > next;
        bool heading = alone && !followed && is_heading(from, to);
        if (!wrapped || heading) end_block(&b);
        b.now.level = heading ? 2 : 0;
        put_plain(&b, from, to);
        put_character(&b, ' ');
        b.now.level = 0;
        /* A short line in the middle of a paragraph is a verse or an address: it stays alone. */
        if (!wrapped || heading) end_block(&b);
        else if (followed && to - at < 45) end_line(&b);
        alone = false;
    }
    end_block(&b);
}

/* ---- Markdown ---- */

static const char *find(const char *at, const char *end, const char *what) {
    size_t length = strlen(what);
    for (; at + length <= end; at++) if (!memcmp(at, what, length)) return at;
    return NULL;
}
/* "[text](link)": the text is read on, the link is skipped. NULL when it is none. */
static const char *link_end(const char *at, const char *end, const char **text_end, const char **link) {
    const char *close = find(at, end, "](");
    const char *stop = close ? memchr(close, ')', (size_t)(end - close)) : NULL;
    if (!stop) return NULL;
    *text_end = close;
    *link = close + 2;
    return stop + 1;
}
static void put_inline(builder *b, const char *at, const char *end, const char *base) {
    bool code = false;
    for (const char *from = at, *to, *link; at < end;) {
        char before = at > from ? at[-1] : ' ', after = at + 1 < end ? at[1] : ' ';
        if (*at == '\\' && at + 1 < end && ispunct((unsigned char)at[1])) { put_character(b, (unsigned char)at[1]); at += 2; }
        else if (*at == '`') { code = !code; at++; }
        else if (code) put_plain(b, at, at + 1), at++;
        else if ((*at == '*' || *at == '_') && after == *at) { b->now.bold = !b->now.bold; at += 2; }
        else if (*at == '*' && (b->now.italic || !isspace((unsigned char)after))) { b->now.italic = !b->now.italic; at++; }
        else if (*at == '_' && (b->now.italic ? !isalnum((unsigned char)after) : !isalnum((unsigned char)before))) { b->now.italic = !b->now.italic; at++; }
        else if (*at == '!' && after == '[' && (to = link_end(at + 2, end, &(const char *){NULL}, &link))) {
            char name[1024], target[1024];
            snprintf(target, sizeof(target), "%.*s", (int)strcspn(link, " )"), link);
            if (resolve(base, target, name, sizeof(name), NULL, 0)) put_picture(b, name);
            at = to;
        } else if (*at == '[' && link_end(at + 1, end, &to, &link)) {
            const char *on = link_end(at + 1, end, &to, &link);
            put_inline(b, at + 1, to, base);
            at = on;
        } else put_character(b, next_character(&at, end));
    }
}
static size_t count_of(const char *at, const char *to, char c) { size_t n = 0; while (at + n < to && at[n] == c) n++; return n; }
/* A row of three or more of one of these, and nothing else. */
static bool is_row(const char *at, const char *to, const char *of) {
    int count = 0;
    for (const char *c = at; c < to; c++) { if (*c == ' ') continue; if (*c != *at) return false; count++; }
    return count > 2 && strchr(of, *at);
}
/* How long "- " or "12. " is, or 0. */
static size_t item_mark(const char *at, const char *to) {
    if (to - at > 1 && strchr("-*+", *at) && at[1] == ' ') return 2;
    size_t digits = 0;
    while (at + digits < to && digits < 4 && isdigit((unsigned char)at[digits])) digits++;
    return digits && at + digits + 1 < to && strchr(".)", at[digits]) && at[digits + 1] == ' ' ? digits + 2 : 0;
}
static void start_block(builder *b) { end_block(b); b->now = (manner){0}; }
static void read_line(builder *b, const char *at, const char *to, const char *base) {
    size_t deep = count_of(at, to, ' '), level, length;
    at += deep;
    for (; at < to && *at == '>'; at += at + 1 < to && at[1] == ' ' ? 2 : 1) {
        if (!b->open) b->now.indent = 1;
    }
    if (at == to) start_block(b);
    else if ((level = count_of(at, to, '#')) && level < 7 && at + level < to && at[level] == ' ') {
        start_block(b);
        b->now.level = (uint8_t)level;
        const char *stop = to;
        while (stop > at + level && (stop[-1] == '#' || stop[-1] == ' ')) stop--;
        put_inline(b, at + level, stop, base);
        start_block(b);
    } else if (is_row(at, to, "=-") && b->open && !memchr(at, ' ', (size_t)(to - at))) {       /* under a heading */
        block *last = &b->c->blocks[b->c->count - 1];
        last->kind = HEADING;
        last->level = *at == '=' ? 1 : 2;
        start_block(b);
    } else if (is_row(at, to, "-*_")) { start_block(b); put_rule(b); }
    else if ((length = item_mark(at, to))) {
        start_block(b);
        b->now.indent = (uint8_t)(deep / 2 > 3 ? 4 : deep / 2 + 1);
        if (isdigit((unsigned char)*at)) snprintf(b->bullet, sizeof(b->bullet), "%.*s", (int)length, at);
        else snprintf(b->bullet, sizeof(b->bullet), "• ");
        put_inline(b, at + length, to, base);
        put_character(b, ' ');
    } else { put_inline(b, at, to, base); put_character(b, ' '); }
}
void read_markdown(chapter *c, const char *data, size_t size, const char *base) {
    const char *end = data + size, *at = data;
    builder b = {.c = c};
    if (size > 4 && !memcmp(data, "---\n", 4)) {       /* notes of a program at the top */
        const char *stop = find(data + 4, end, "\n---");
        if (stop) at = line_end(stop + 1, end);
    }
    for (bool fenced = false; at < end;) {
        const char *to = line_end(at, end), *next = to + 1, *from = at;
        while (from < to && *from == ' ') from++;
        bool fence = to - from > 2 && (!memcmp(from, "```", 3) || !memcmp(from, "~~~", 3));
        if (fence) { start_block(&b); fenced = !fenced; b.now.as_is = fenced; b.gap = true; }
        else if (fenced) { put_plain(&b, at, to); end_line(&b); }
        else {
            bool broken = to - at > 2 && to[-1] == ' ' && to[-2] == ' ';
            read_line(&b, at, shorter(at, to), base);
            if (broken && b.open) end_line(&b);
        }
        at = next;
    }
    end_block(&b);
}
