/* The servers and settings in the app's own files. SPDX-License-Identifier: MIT */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "app.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* A line of "servers": these, with a tab between. */
enum { NUMBER, TYPE, NAME, FOLDER, SONGS, URL, USER, LOGIN, MEMBER, DEVICE, PARTS };

static void no_tabs(char *text) {
    for (; *text; text++) if ((unsigned char)*text < 32) *text = ' ';
}
char *file_of(const server *s, const char *what, char name[40]) {
    snprintf(name, 40, "%s-%d", what, s->number);
    return name;
}

void save_settings(const app *a) {
    char text[60];
    y2_save(a->p, "settings", text, (size_t)snprintf(text, sizeof(text), "%s %d %d", *a->storage ? a->storage : "-", a->quality, a->video_quality));
}
void save_servers(const app *a) {
    char *text = NULL;
    size_t size = 0;
    FILE *to = open_memstream(&text, &size);
    for (int i = 0; to && i < a->count; i++) {
        const server *s = a->all[i];
        fprintf(to, "%d\t%s\t%s\t%s\t%d\t%s\t%s\t%s\t%s\t%s\n", s->number, s->type, s->name, s->folder, s->songs, s->at.url, s->at.user,
                s->at.login, s->at.member, s->at.device);
    }
    if (to && !fclose(to) && y2_save(a->p, "servers", text, size)) perror("save servers");
    free(text);
}
void save_chosen(const app *a, const server *s) {
    char name[40];
    if (y2_save(a->p, file_of(s, "chosen", name), s->chosen, strlen(s->chosen))) perror("save chosen");
}

void save_sync(const app *a, const server *s) {
    char name[40], text[60];
    static uint32_t pixels[ART][ART_SIDE * ART_SIDE];        /* one of zeros is none */
    memset(pixels, 0, sizeof(pixels));
    for (int i = 0; i < ART; i++) if (s->art[i]) memcpy(pixels[i], s->art[i], sizeof(pixels[i]));
    y2_save(a->p, file_of(s, "last", name), text, (size_t)snprintf(text, sizeof(text), "%lld %lld %d", (long long)s->synced, (long long)s->bytes, s->videos));
    y2_save(a->p, file_of(s, "art", name), pixels, sizeof(pixels));
}
static bool empty(const char *data, size_t size) {
    while (size && !*data) { data++; size--; }
    return !size;
}
static void load_sync(const app *a, server *s) {
    char name[40], *text = y2_load(a->p, file_of(s, "last", name), NULL);
    long long when = 0, bytes = 0;
    if (text && sscanf(text, "%lld %lld %d", &when, &bytes, &s->videos) >= 2) { s->synced = when; s->bytes = bytes; }
    free(text);
    size_t size = 0, one = ART_SIDE * ART_SIDE * sizeof(uint32_t);
    text = y2_load(a->p, file_of(s, "art", name), &size);
    for (size_t i = 0; text && i < ART && size == ART * one; i++)
        if (!empty(text + i * one, one) && (s->art[i] = malloc(one))) memcpy(s->art[i], text + i * one, one);
    free(text);
}

static bool take_line(app *a, char *line) {
    char *part[PARTS] = {line}, name[40];
    for (int i = 1; i < PARTS; i++) {
        char *tab = strchr(part[i - 1], '\t');
        if (!tab) return true;       /* damaged: not a server */
        *tab = 0; part[i] = tab + 1;
    }
    server *s = calloc(1, sizeof(*s));
    if (!s) return false;
    s->number = atoi(part[NUMBER]); s->songs = atoi(part[SONGS]);
    snprintf(s->type, sizeof(s->type), "%s", part[TYPE]);
    snprintf(s->name, sizeof(s->name), "%s", part[NAME]);
    snprintf(s->folder, sizeof(s->folder), "%s", part[FOLDER]);
    snprintf(s->at.url, sizeof(s->at.url), "%s", part[URL]);
    snprintf(s->at.user, sizeof(s->at.user), "%s", part[USER]);
    snprintf(s->at.login, sizeof(s->at.login), "%s", part[LOGIN]);
    snprintf(s->at.member, sizeof(s->at.member), "%s", part[MEMBER]);
    snprintf(s->at.device, sizeof(s->at.device), "%s", part[DEVICE]);
    s->kind = service_named(s->type);
    s->chosen = y2_load(a->p, file_of(s, "chosen", name), NULL);
    if (!s->chosen) s->chosen = strdup("");
    load_sync(a, s);
    a->all[a->count++] = s;
    return s->chosen;
}
bool load_all(app *a) {
    char *text = y2_load(a->p, "settings", NULL);
    if (text) sscanf(text, "%11s %d %d", a->storage, &a->quality, &a->video_quality);
    free(text);
    if (strcmp(a->storage, "sd") && strcmp(a->storage, "internal")) *a->storage = 0;
    text = y2_load(a->p, "servers", NULL);
    bool good = true;
    for (char *line = text, *end; good && line && a->count < SERVERS && (end = strchr(line, '\n')); line = end + 1) {
        *end = 0;
        good = take_line(a, line);
    }
    free(text);
    return good;
}

/* Reborn takes what lies in folders of these names for audiobooks or podcasts. */
static bool is_shelf(const char *name) {
    static const char *const shelves[] = {"audiobook", "audio book", "podcast", "hörbuch", "hörbücher", "hoerbuch", "hoerbuecher", "horbuch",
                                          "horbucher", "hörspiel", "hoerspiel", "horspiel"};
    for (size_t i = 0; i < sizeof(shelves) / sizeof(*shelves); i++) if (has_text(name, shelves[i])) return true;
    return false;
}
static bool taken(const app *a, const char *name) {
    for (int i = 0; i < a->count; i++) if (!strcasecmp(a->all[i]->name, name) || !strcasecmp(a->all[i]->folder, name)) return true;
    return false;
}
server *add_server(app *a, const service *kind, const account *at, const char *name) {
    server *s = a->count < SERVERS ? calloc(1, sizeof(*s)) : NULL;
    char *chosen = strdup(""), *safe;
    char wanted[90];
    if (!s || !chosen) { free(s); free(chosen); return NULL; }
    for (int i = 0; i < a->count; i++) if (a->all[i]->number >= s->number) s->number = a->all[i]->number + 1;
    snprintf(wanted, sizeof(wanted), "%.79s", is_shelf(name) ? kind->name : name);
    while ((wanted[strlen(wanted) - 1] & 0xC0) == 0x80) wanted[strlen(wanted) - 1] = 0;      /* a cut letter */
    no_tabs(wanted);
    snprintf(s->name, sizeof(s->name), "%s", wanted);
    for (int i = 2; taken(a, s->name); i++) snprintf(s->name, sizeof(s->name), "%s %d", wanted, i);
    safe = y2_music_name(s->name);
    snprintf(s->folder, sizeof(s->folder), "%s", safe ? safe : "Server");
    free(safe);
    snprintf(s->type, sizeof(s->type), "%s", kind->id);
    s->kind = kind; s->at = *at; s->chosen = chosen; s->songs = -1;
    no_tabs(s->at.user);
    a->all[a->count++] = s;
    save_servers(a);
    save_chosen(a, s);
    return s;
}
void free_server(server *s) {
    explicit_bzero(&s->at, sizeof(s->at));
    for (int i = 0; i < ART; i++) free(s->art[i]);
    free(s->chosen); free(s);
}
void drop_server(app *a, server *s) {
    int i = 0;
    char name[40];
    while (i < a->count && a->all[i] != s) i++;
    for (a->count--; i < a->count; i++) a->all[i] = a->all[i + 1];
    save_servers(a);
    y2_save(a->p, file_of(s, "chosen", name), "", 0);
    y2_save(a->p, file_of(s, "index", name), "", 0);
    y2_save(a->p, file_of(s, "last", name), "", 0);
    y2_save(a->p, file_of(s, "art", name), "", 0);
    free_server(s);
}
