/* Memory, names and encodings. SPDX-License-Identifier: MIT */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "book.h"
#include "encodings.h"
#include <ctype.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>

void *must(void *memory) {
    if (memory) return memory;
    fprintf(stderr, "no memory left\n");
    exit(1);
}
void *grown(void *list, int count, int *room, size_t one) {
    if (count < *room) return list;
    *room = *room ? *room * 2 : 16;
    return must(realloc(list, (size_t)*room * one));
}
char *copy_of(const char *from, size_t size) {
    char *to = must(malloc(size + 1));
    memcpy(to, from, size);
    to[size] = 0;
    return to;
}
void tidy(char *text) {
    char *to = text;
    for (const char *at = text; *at; at++) {
        if ((unsigned char)*at > ' ') *to++ = *at;
        else if (to > text && to[-1] != ' ') *to++ = ' ';
    }
    if (to > text && to[-1] == ' ') to--;
    *to = 0;
}
bool ends_with(const char *name, const char *ending) {
    size_t all = strlen(name), length = strlen(ending);
    return all > length && !strcasecmp(name + all - length, ending);
}

static int hex(char c) { return isdigit((unsigned char)c) ? c - '0' : isxdigit((unsigned char)c) ? (c | 32) - 'a' + 10 : -1; }
bool resolve(const char *base, const char *href, char *out, size_t size, char *anchor, size_t anchor_size) {
    const char *hash = strchrnul(href, '#'), *folder = strrchr(base, '/'), *colon = memchr(href, ':', (size_t)(hash - href));
    if (anchor) snprintf(anchor, anchor_size, "%s", *hash ? hash + 1 : "");
    if (colon) return false;
    if (hash == href) return (size_t)snprintf(out, size, "%s", base) < size;
    char whole[2048];
    size_t used = *href == '/' || !folder ? 0 : (size_t)(folder - base) + 1;
    if (used + (size_t)(hash - href) >= sizeof(whole)) return false;
    memcpy(whole, base, used);
    for (const char *at = href; at < hash; at++) {
        bool coded = *at == '%' && hash - at > 2 && hex(at[1]) >= 0 && hex(at[2]) >= 0;
        whole[used++] = coded ? (char)(hex(at[1]) * 16 + hex(at[2])) : *at;
        if (coded) at += 2;
    }
    whole[used] = 0;
    size_t length = 0;
    for (char *rest, *step = strtok_r(whole, "/", &rest); step; step = strtok_r(NULL, "/", &rest)) {
        if (!strcmp(step, ".")) continue;
        if (!strcmp(step, "..")) {
            if (!length) return false;
            while (length && out[--length] != '/') {}
            continue;
        }
        int more = snprintf(out + length, size - length, "%s%s", length ? "/" : "", step);
        if ((length += (size_t)more) >= size) return false;
    }
    out[length] = 0;
    return length > 0;
}

int put_utf8(char *to, unsigned code) {
    if (code < 0x80) { to[0] = (char)code; return 1; }
    if (code < 0x800) { to[0] = (char)(0xC0 | code >> 6); to[1] = (char)(0x80 | (code & 63)); return 2; }
    if (code < 0x10000) {
        to[0] = (char)(0xE0 | code >> 12); to[1] = (char)(0x80 | (code >> 6 & 63)); to[2] = (char)(0x80 | (code & 63));
        return 3;
    }
    to[0] = (char)(0xF0 | (code >> 18 & 7)); to[1] = (char)(0x80 | (code >> 12 & 63));
    to[2] = (char)(0x80 | (code >> 6 & 63)); to[3] = (char)(0x80 | (code & 63));
    return 4;
}
static bool is_utf8(const unsigned char *s, size_t size) {
    for (size_t i = 0; i < size;) {
        int more = s[i] < 0x80 ? 0 : s[i] >= 0xC2 && s[i] < 0xE0 ? 1 : (s[i] & 0xF0) == 0xE0 ? 2 : s[i] >= 0xF0 && s[i] < 0xF5 ? 3 : -1;
        if (more < 0 || i + (size_t)more >= size + !more) return false;
        for (i++; more; more--, i++) if ((s[i] & 0xC0) != 0x80) return false;
    }
    return true;
}
char *to_utf8(char *data, size_t *size, const char *named) {
    const unsigned char *s = (const unsigned char *)data;
    size_t from = 0, used = 0, count = *size;
    bool little = count > 1 && s[0] == 0xFF && s[1] == 0xFE, big = count > 1 && s[0] == 0xFE && s[1] == 0xFF;
    if (!little && !big) {
        if (count > 2 && !memcmp(s, "\xEF\xBB\xBF", 3)) from = 3;
        if (is_utf8(s + from, count - from)) {
            memmove(data, data + from, count - from);
            data[*size = count - from] = 0;
            return data;
        }
    }
    const unsigned short *table = strstr(named, "1251") ? windows_1251 : strstr(named, "1250") || strstr(named, "8859-2") ? windows_1250 : windows_1252;
    char *out = must(malloc(count * 3 + 1));
    if (little || big) {
        for (size_t i = 2; i + 1 < count; i += 2) {
            unsigned code = little ? s[i] | (unsigned)s[i + 1] << 8 : (unsigned)s[i] << 8 | s[i + 1];
            used += (size_t)put_utf8(out + used, code >= 0xD800 && code < 0xE000 ? 0xFFFD : code);
        }
    } else {
        for (size_t i = from; i < count; i++) used += (size_t)put_utf8(out + used, s[i] < 128 ? s[i] : table[s[i] - 128] ? table[s[i] - 128] : 0xFFFD);
    }
    out[used] = 0;
    *size = used;
    free(data);
    return out;
}
