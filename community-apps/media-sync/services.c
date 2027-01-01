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
const char SIGN_IN_AGAIN[] = "The server no longer accepts this sign-in. Open the server here and sign in again.";

const service *service_named(const char *id) {
    for (const service *const *one = services; *one; one++)
        if (!strcmp((*one)->id, id)) return *one;
    return NULL;
}

bool entries_add(entries *to, const char *id, const char *name) {
    if (!*id || strlen(id) >= sizeof(to->all->id)) return true;          /* a cut id would be another one */
    if (to->count == to->room) {
        int room = to->room ? to->room * 2 : 64;
        entry *more = realloc(to->all, (size_t)room * sizeof(*more));
        if (!more) return false;
        to->all = more; to->room = room;
    }
    entry *one = &to->all[to->count++];
    snprintf(one->id, sizeof(one->id), "%s", id);
    snprintf(one->name, sizeof(one->name), "%s", *name ? name : "Unknown");
    return true;
}
bool has_text(const char *text, const char *part) { return !*part || strcasestr(text, part); }
