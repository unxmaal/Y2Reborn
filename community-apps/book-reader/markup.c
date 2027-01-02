/* The pieces of HTML and XML, as forgiving as a browser. SPDX-License-Identifier: MIT */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "markup.h"
#include "entities.h"
#include <ctype.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>

static bool space(char c) { return c == ' ' || (c >= '\t' && c <= '\r'); }
static const char *after(const markup *m, const char *what) {
    const char *found = memmem(m->at, (size_t)(m->end - m->at), what, strlen(what));
    return found ? found + strlen(what) : m->end;
}
/* Where a tag ends; a ">" inside quotes doesn't count. */
static const char *tag_end(const char *at, const char *end) {
    char quote = 0;
    for (; at < end; at++) {
        if (quote) { if (*at == quote) quote = 0; }
        else if (*at == '"' || *at == '\'') { if (at[-1] == '=' || space(at[-1])) quote = *at; }
        else if (*at == '>') break;
    }
    return at;
}
static void read_name(piece *got, const char **at, const char *end) {
    size_t length = 0;
    for (; *at < end && !space(**at) && **at != '/' && **at != '>'; (*at)++) {
        if (**at == ':') length = 0;
        else if (length + 1 < sizeof(got->name)) got->name[length++] = (char)tolower((unsigned char)**at);
    }
    got->name[length] = 0;
}
/* "<script>" and "<style>" hold text that only their own end tag ends. */
static void skip_raw(markup *m, const char *name) {
    size_t length = strlen(name);
    while (m->at < m->end) {
        const char *to = memmem(m->at, (size_t)(m->end - m->at), "</", 2);
        if (!to) { m->at = m->end; return; }
        m->at = to;
        if ((size_t)(m->end - to) > length + 2 && !strncasecmp(to + 2, name, length)) return;
        m->at += 2;
    }
}
bool next_piece(markup *m, piece *got) {
    for (;;) {
        *got = (piece){.from = m->at};
        if (m->at >= m->end) return false;
        bool tag = *m->at == '<' && m->end - m->at > 1 && (isalpha((unsigned char)m->at[1]) || strchr("/!?_", m->at[1]));
        if (!tag) {
            got->kind = WORDS;
            do m->at++; while (m->at < m->end && *m->at != '<');
            got->to = m->at;
            return true;
        }
        size_t left = (size_t)(m->end - m->at);
        if (left > 3 && !memcmp(m->at, "<!--", 4)) { m->at += 4; m->at = after(m, "-->"); continue; }
        if (left > 8 && !memcmp(m->at, "<![CDATA[", 9)) {
            got->kind = WORDS;
            got->from = m->at += 9;
            m->at = after(m, "]]>");
            got->to = m->at - got->from >= 3 && !memcmp(m->at - 3, "]]>", 3) ? m->at - 3 : m->at;
            return true;
        }
        const char *at = m->at + 1, *to = tag_end(at, m->end);
        m->at = to < m->end ? to + 1 : to;
        if (*at == '!' || *at == '?') continue;
        got->kind = *at == '/' ? CLOSED : OPENED;
        if (*at == '/') at++;
        read_name(got, &at, to);
        got->from = at;
        got->to = to;
        got->empty = got->kind == OPENED && to > at && to[-1] == '/';
        if (got->kind == OPENED && !got->empty && (!strcmp(got->name, "script") || !strcmp(got->name, "style"))) skip_raw(m, got->name);
        return true;
    }
}
unsigned next_character(const char **at, const char *end) {
    const unsigned char *s = (const unsigned char *)*at;
    if (*s == '&') {
        const char *from = *at + 1, *stop = from;
        while (stop < end && stop - from < 10 && (isalnum((unsigned char)*stop) || *stop == '#')) stop++;
        size_t length = (size_t)(stop - from);
        unsigned code = 0;
        if (length > 1 && *from == '#') {
            bool hex = (from[1] | 32) == 'x';
            char number[12] = {0};
            memcpy(number, from + 1 + hex, length - 1 - hex);
            unsigned long long value = strtoull(number, NULL, hex ? 16 : 10);
            code = value > 0x10FFFF || (value >= 0xD800 && value < 0xE000) ? 0xFFFD : (unsigned)value;
        }
        for (size_t i = 0; !code && length && stop < end && *stop == ';' && i < sizeof(entities) / sizeof(*entities); i++)
            if (strlen(entities[i].name) == length && !memcmp(entities[i].name, from, length)) code = entities[i].code;
        if (code) { *at = stop < end && *stop == ';' ? stop + 1 : stop; return code; }
    }
    int more = *s < 0xC0 ? 0 : *s < 0xE0 ? 1 : *s < 0xF0 ? 2 : 3;
    unsigned code = more ? *s & (0x3Fu >> more) : *s;
    for ((*at)++; more && *at < end; more--, (*at)++) code = code << 6 | (**(const unsigned char *const *)at & 63);
    return code;
}
bool attribute(const piece *tag, const char *name, char *value, size_t size) {
    size_t wanted = strlen(name);
    for (const char *at = tag->from; at < tag->to;) {
        while (at < tag->to && (space(*at) || *at == '/')) at++;
        const char *from = at;
        for (; at < tag->to && !space(*at) && *at != '=' && *at != '/'; at++) if (*at == ':') from = at + 1;
        bool found = (size_t)(at - from) == wanted && !strncasecmp(from, name, wanted);
        while (at < tag->to && space(*at)) at++;
        const char *begin = at, *stop = at;
        if (at < tag->to && *at == '=') {
            for (at++; at < tag->to && space(*at);) at++;
            char quote = at < tag->to && (*at == '"' || *at == '\'') ? *at++ : 0;
            begin = at;
            while (at < tag->to && (quote ? *at != quote : !space(*at))) at++;
            stop = at;
            if (quote && at < tag->to) at++;
        } else if (at == from) at++;         /* something that is no attribute */
        if (!found) continue;
        size_t used = 0;
        while (begin < stop && used + 5 < size) used += (size_t)put_utf8(value + used, next_character(&begin, stop));
        value[used] = 0;
        return true;
    }
    *value = 0;
    return false;
}
void inner_text(markup *m, const char *name, char *text, size_t size) {
    piece got;
    size_t used = 0;
    for (int deep = 1; deep && next_piece(m, &got);) {
        if (got.kind == OPENED && !got.empty && !strcmp(got.name, name)) deep++;
        if (got.kind == CLOSED && !strcmp(got.name, name)) deep--;
        if (got.kind != WORDS) { if (used && used + 5 < size && !strcmp(got.name, "br")) text[used++] = ' '; continue; }
        while (got.from < got.to && used + 5 < size) used += (size_t)put_utf8(text + used, next_character(&got.from, got.to));
    }
    text[used] = 0;
    tidy(text);
}
