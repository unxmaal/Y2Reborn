/* The services this app knows, and what their files share. SPDX-License-Identifier: MIT */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "service.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

extern const service jellyfin, subsonic;
/* A new one: its file in services/, its name above, and here. */
const service *const services[] = {&jellyfin, &subsonic, NULL};

const char GONE[] = "The server no longer has this.";
const char NO_ANSWER[] = "The server doesn't answer. Check Wi-Fi and the server.";
const char NO_MEMORY[] = "There is not enough memory. Choose less at once.";
const char SIGN_IN_AGAIN[] = "The server no longer accepts this sign-in. Open the server and choose Account.";

const service *service_named(const char *id) {
    for (const service *const *one = services; *one; one++)
        if (!strcmp((*one)->id, id)) return *one;
    return NULL;
}
bool has_group(const service *s, group g) { return g < MOVIES || s->videos; }

entry an_entry(const char *id, const char *name, const char *about, const char *cover) {
    entry one = {0};
    if (strlen(id) >= sizeof(one.id)) return one;            /* a cut id would be another one */
    snprintf(one.id, sizeof(one.id), "%s", id);
    snprintf(one.name, sizeof(one.name), "%s", *name ? name : "Unknown");
    snprintf(one.about, sizeof(one.about), "%s", about);
    if (strlen(cover) < sizeof(one.cover)) snprintf(one.cover, sizeof(one.cover), "%s", cover);
    return one;
}
void count_text(char *text, size_t size, int64_t count, const char *what) {
    *text = 0;
    if (count > 0) snprintf(text, size, "%lld %s%s", (long long)count, what, count == 1 ? "" : "s");
}
bool entries_add(entries *to, const entry *one) {
    if (!*one->id) return true;
    if (to->count == to->room) {
        int room = to->room ? to->room * 2 : 64;
        entry *more = realloc(to->all, (size_t)room * sizeof(*more));
        if (!more) return false;
        to->all = more; to->room = room;
    }
    to->all[to->count++] = *one;
    return true;
}
bool has_text(const char *text, const char *part) { return !*part || strcasestr(text, part); }
