/* The rules of a good sync:
 *  - nothing is removed unless every list came whole, and the owner said yes;
 *  - what is there and unchanged is not loaded again, also after a break;
 *  - a full or missing storage ends it at once, one bad song doesn't.
 * The system does the rest: a file is there whole or not at all. SPDX-License-Identifier: MIT */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "sync.h"
#include "md5.h"
#include "mp3.h"
#include <errno.h>
#include <poll.h>
#include <search.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* ---- What is wanted ---- */

/* Cards don't tell capital letters apart. */
static int by_path(const void *a, const void *b) { return strcasecmp(((const wanted *)a)->path, ((const wanted *)b)->path); }
static int by_id(const void *a, const void *b) { return strcmp(((const wanted *)a)->id, ((const wanted *)b)->id); }
static wanted *at_path(const sync_job *s, const char *path) {
    void *found = tfind(&(wanted){.path = (char *)path}, &s->by_path, by_path);
    return found ? *(wanted **)found : NULL;
}
static wanted *add(sync_job *s, char *path, const char *title, const char *a, const char *b, const char *c) {
    if (s->count == s->room) {
        int room = s->room ? s->room * 2 : 256;
        wanted **more = realloc(s->all, (size_t)room * sizeof(*more));
        if (!more) { free(path); return NULL; }
        s->all = more; s->room = room;
    }
    wanted *w = calloc(1, sizeof(*w));
    if (!w) { free(path); return NULL; }
    w->path = path; w->title = strdup(title);
    md5(w->key, (const char *const[]){a, "/", b, "/", c, NULL});
    tsearch(w, &s->by_path, by_path);
    return s->all[s->count++] = w;
}
static bool plays(const char *kind) {
    static const char all[] = " flac mp3 aac m4a m4b ogg oga opus wav aiff aif aifc ape wv ";
    char word[16];
    return *kind && (size_t)snprintf(word, sizeof(word), " %s ", kind) < sizeof(word) && strcasestr(all, word);
}
/* The cover beside the songs, for those that carry none inside. */
static void want_cover(sync_job *s, const char *id, const char *folder) {
    char *path;
    if (!*id || asprintf(&path, "%s/cover.jpg", folder) < 0) return;
    if (at_path(s, path)) { free(path); return; }
    wanted *w = add(s, path, "", "cover", id, "");
    if (w) w->id = strdup(id);
}
/* sd/Server/Artist/Album/1-02 Title.flac, to free(); and its folder. */
static char *path_of(const sync_job *s, const song *one, const char *kind, char **folder) {
    char number[24] = "", mark[33], *path = NULL;
    char *artist = y2_music_name(*one->artist ? one->artist : "Unknown Artist");
    char *album = y2_music_name(*one->album ? one->album : "Unknown Album");
    char *name = y2_music_name(*one->title ? one->title : "Unknown");
    if (one->track > 0 && one->disc > 1) snprintf(number, sizeof(number), "%d-%02d ", one->disc, one->track);
    else if (one->track > 0) snprintf(number, sizeof(number), "%02d ", one->track);
    *folder = NULL;
    if (artist && album && name && asprintf(folder, "%s/%s/%s/%s", s->storage, s->folder, artist, album) > 0
        && asprintf(&path, "%s/%s%s.%s", *folder, number, name, kind) > 0 && at_path(s, path)) {
        md5(mark, (const char *const[]){one->id, NULL});       /* two songs of one name: the later one gets a mark of its own */
        free(path);
        if (asprintf(&path, "%s/%s%s (%.6s).%s", *folder, number, name, mark, kind) < 0) path = NULL;
    }
    free(artist); free(album); free(name);
    return path;
}
static const wanted *want_song(sync_job *s, const song *one) {
    void *had = tfind(&(wanted){.id = (char *)one->id}, &s->by_id, by_id);
    if (had) return *(wanted **)had;
    int mp3 = s->quality ? s->quality : plays(one->kind) ? 0 : 320;
    char quality[12], size[24] = "", *folder, *path = path_of(s, one, mp3 ? "mp3" : one->kind, &folder);
    snprintf(quality, sizeof(quality), "%d", mp3);
    if (one->size > 0) snprintf(size, sizeof(size), "%lld", (long long)one->size);
    wanted *w = path ? add(s, path, *one->title ? one->title : "Unknown", one->id, quality, size) : NULL;
    if (w) {
        w->song = true; w->id = strdup(one->id); w->mp3 = mp3;
        w->size = mp3 ? 0 : one->size;
        w->ms = one->ms;
        tsearch(w, &s->by_id, by_id);
        want_cover(s, one->cover, folder);
    }
    free(folder);
    return w;
}
/* The playlist `text`, under a name that is not taken. */
static void want_playlist(sync_job *s, const char *name, char *text) {
    char mark[33], *path = NULL, *safe = y2_music_name(name);
    if (safe && asprintf(&path, "%s/%s/Playlists/%s.m3u8", s->storage, s->folder, safe) > 0 && at_path(s, path)) {
        md5(mark, (const char *const[]){text, NULL});
        free(path);
        if (asprintf(&path, "%s/%s/Playlists/%s (%.6s).m3u8", s->storage, s->folder, safe, mark) < 0) path = NULL;
    }
    wanted *w = path ? add(s, path, name, "list", text, "") : NULL;
    if (w) w->text = text; else free(text);
    free(safe);
}
typedef struct { sync_job *s; FILE *playlist; } taking;
static void take(void *with, const song *one) {
    taking *to = with;
    const wanted *w = *one->id ? want_song(to->s, one) : NULL;
    /* From Playlists/ up to the server's folder, and down to the song: it works on any storage and computer. */
    if (w && one->in_playlist) fprintf(to->playlist, "../%s\n", w->path + strlen(to->s->storage) + strlen(to->s->folder) + 2);
}
const char *sync_want(sync_job *s, group g, const char *id, const char *playlist) {
    char *text = NULL;
    size_t size = 0;
    taking to = {.s = s, .playlist = open_memstream(&text, &size)};
    if (!to.playlist) return NO_MEMORY;
    const char *problem = s->kind->songs(s->p, s->from, g, id, take, &to);
    fclose(to.playlist);
    if (size && !problem && playlist) want_playlist(s, playlist, text); else free(text);
    return problem == GONE ? NULL : problem;
}

/* ---- What is there ---- */

/* "key path" lines: what was loaded as what. What is there under its name and key hasn't changed; one that nothing is
 * known of (the app was removed, the player went off) is the same when its size is. */
static void compare_index(sync_job *s) {
    char *index = y2_load(s->p, s->index, NULL);
    for (char *line = index, *end; line && strlen(line) > 33 && (end = strchr(line, '\n')); line = end + 1) {
        *end = 0;
        wanted *w = at_path(s, line + 33);
        if (w && w->there && w->loaded == UNKNOWN) w->loaded = strncmp(line, w->key, 32) ? OTHER : SAME;
    }
    free(index);
    for (int i = 0; i < s->count; i++) {
        wanted *w = s->all[i];
        w->there = w->there && (w->loaded == SAME || (w->loaded == UNKNOWN && w->size && w->size == w->held));
    }
}
/* Another server's files are none of this one's business. */
static bool in_folder(const sync_job *s, const char *path) {
    const char *rest = strchr(path, '/');
    size_t length = strlen(s->folder);
    return rest && !strncasecmp(rest + 1, s->folder, length) && rest[1 + length] == '/';
}
const char *sync_compare(sync_job *s) {
    y2_storage storages[2];
    int held[2] = {0}, count = y2_music_storages(s->p, storages), files = 0;
    bool there = false;
    if (count < 0) return y2_music_problem(errno);
    for (int i = 0; i < count; i++) {
        held[i] = y2_music_list(s->p, storages[i].id, &s->held[i]);
        if (held[i] < 0) return y2_music_problem(errno);
        files += held[i];
        if (strcmp(storages[i].id, s->storage)) continue;
        there = true;
        if (storages[i].problem) return storages[i].problem;
    }
    if (!there) return y2_music_problem(ENODEV);
    s->old = malloc((size_t)(files + 1) * sizeof(*s->old));
    if (!s->old) return NO_MEMORY;
    for (int i = 0; i < count; i++)
        for (int k = 0; k < held[i]; k++) {
            y2_music_file *file = &s->held[i][k];
            if (!in_folder(s, file->path)) { s->files += !strcmp(storages[i].id, s->storage); continue; }
            wanted *w = at_path(s, file->path);
            if (w) { w->there = true; w->held = file->size; }
            else { s->old[s->old_count++] = file; s->old_size += file->size; }
        }
    compare_index(s);
    s->files += s->count;
    for (int i = 0; i < s->count; i++) {
        const wanted *w = s->all[i];
        s->songs += w->song;
        if (w->there || !w->song) continue;
        s->missing++;
        s->missing_size += w->size;
    }
    return NULL;
}
static bool is_song(const char *path) {
    const char *kind = strrchr(path, '.');
    return kind && plays(kind + 1);
}
int sync_remove_old(sync_job *s) {
    int songs = 0;
    for (int i = 0; i < s->old_count; i++) {
        if (y2_music_remove(s->p, s->old[i]->path) && errno != ENOENT) return -1;
        songs += is_song(s->old[i]->path);
    }
    return songs;
}

/* ---- Loading ---- */

static void save_index(const sync_job *s) {
    char *text = NULL;
    size_t size = 0;
    FILE *to = open_memstream(&text, &size);
    for (int i = 0; to && i < s->count; i++)
        if (s->all[i]->there) fprintf(to, "%s %s\n", s->all[i]->key, s->all[i]->path);
    if (to && !fclose(to)) y2_save(s->p, s->index, text, size);
    free(text);
}
typedef struct { const sync_job *s; const wanted *w; int done; bool stopped; mp3_length heard; } step;
static bool go_on(void *with, int64_t have, int64_t all) {
    step *at = with;
    if (!all) all = at->w->size;
    int part = all > 0 ? (int)(have * 100 / all) : -1;
    at->stopped = !at->s->show(at->s->with, at->w->title, at->done, at->s->missing, part);
    return !at->stopped;
}
/* A song that the server converts has no known size; whether it came whole shows in how long it plays. */
static void look(void *with, const char *data, size_t size) { mp3_take(&((step *)with)->heard, data, size); }
static bool whole(void *with) {
    const step *at = with;
    return at->heard.ms + 3000 >= (double)at->w->ms * 0.98;
}
static int load_from(step *at, const char *address) {
    char text[700];
    at->s->kind->header(at->s->from, text, sizeof(text));
    const char *const headers[] = {text, NULL};
    bool listen = at->w->mp3 && at->w->ms;
    at->heard = (mp3_length){0};
    return y2_music_load_checked(at->s->p, address, *text ? headers : NULL, at->w->path,
                                 &(y2_music_check){.go_on = go_on, .look = listen ? look : NULL, .whole = listen ? whole : NULL, .with = at});
}
/* The status of the server, or -1 with errno set. */
static int load_one(step *at) {
    const sync_job *s = at->s;
    const wanted *w = at->w;
    if (w->text) {
        y2_music *file = y2_music_add(s->p, w->path, (int64_t)strlen(w->text));
        if (!file) return -1;
        if (y2_music_write(file, w->text, strlen(w->text))) { y2_music_drop(file); return -1; }
        return y2_music_keep(file) ? -1 : 200;
    }
    char *address = w->song ? s->kind->song(s->from, w->id, w->mp3, false) : s->kind->cover(s->from, w->id);
    int status = address ? load_from(at, address) : -1, error = errno;
    free(address);
    if (w->song && ((status > 400 && status != 401) || (status < 0 && error == EBADMSG)) && (address = s->kind->song(s->from, w->id, w->mp3, true))) {
        status = load_from(at, address);
        error = errno;
        free(address);
    }
    errno = error;
    return status;
}
static bool storage_is_out(int error) {
    return error == ENOSPC || error == ENODEV || error == EROFS || error == EBUSY || error == EAGAIN || error == EACCES;
}
const char *sync_load(sync_job *s, int *loaded, int *failed) {
    static const int pauses[] = {2, 5, 10};
    const char *why = NULL;
    *loaded = *failed = 0;
    save_index(s);                       /* without what is to be replaced */
    for (int i = 0; !why && i < s->count; i++) {
        wanted *w = s->all[i];
        step at = {.s = s, .w = w, .done = *loaded + *failed};
        if (w->there) continue;
        int status = load_one(&at), error = errno;
        for (int again = 0; status < 0 && error == EIO && !at.stopped && again < 3; again++) {
            for (int64_t until = y2_ms() + pauses[again] * 1000; !at.stopped && y2_ms() < until; poll(NULL, 0, 100)) go_on(&at, 0, 0);
            if (!at.stopped) { status = load_one(&at); error = errno; }
        }
        w->there = status == 200;
        if (w->there) { *loaded += w->song; if (*loaded % 10 == 0) save_index(s); continue; }
        if (status == 401) why = SIGN_IN_AGAIN;
        else if (at.stopped || error == ECANCELED) why = "";
        else if (status < 0 && storage_is_out(error)) why = y2_music_problem(error);
        else if (status < 0 && error == EIO) {
            /* One song the server can't give, or no server any more? */
            if (!s->kind->answers(s->p, s->from)) why = "Lost connection to the server.";
        }
        if (!why) *failed += w->song;
    }
    save_index(s);
    return why;
}

static void leave(void *node) { (void)node; }
void sync_free(sync_job *s) {
    tdestroy(s->by_path, leave); tdestroy(s->by_id, leave);
    for (int i = 0; i < s->count; i++) {
        wanted *w = s->all[i];
        free(w->path); free(w->id); free(w->text); free(w->title); free(w);
    }
    free(s->all); free(s->held[0]); free(s->held[1]); free(s->old);
    *s = (sync_job){0};
}
