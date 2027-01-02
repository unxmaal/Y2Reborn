/* The rules of a good sync:
 *  - nothing is removed unless every list came whole, and the owner said yes;
 *  - what is there and unchanged is not loaded again, also after a break;
 *  - a full or missing storage ends it at once, one bad song or video doesn't.
 * The system does the rest: a file is there whole or not at all. SPDX-License-Identifier: MIT */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "sync.h"
#include "md5.h"
#include "mp3.h"
#include "mp4.h"
#include <errno.h>
#include <poll.h>
#include <search.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* ---- What is wanted ---- */

/* Cards don't tell capital letters apart. */
static int by_path(const void *a, const void *b) {
    const wanted *one = a, *other = b;
    return one->video != other->video ? one->video - other->video : strcasecmp(one->path, other->path);
}
static int by_id(const void *a, const void *b) { return strcmp(((const wanted *)a)->id, ((const wanted *)b)->id); }
static wanted *at_path(const sync_job *s, bool video, const char *path) {
    void *found = tfind(&(wanted){.video = video, .path = (char *)path}, &s->by_path, by_path);
    return found ? *(wanted **)found : NULL;
}
static wanted *add(sync_job *s, what is, bool video, char *path, const char *title, const char *a, const char *b, const char *c) {
    if (s->count == s->room) {
        int room = s->room ? s->room * 2 : 256;
        wanted **more = realloc(s->all, (size_t)room * sizeof(*more));
        if (!more) { free(path); return NULL; }
        s->all = more; s->room = room;
    }
    wanted *w = calloc(1, sizeof(*w));
    if (!w) { free(path); return NULL; }
    w->is = is; w->video = video; w->path = path; w->title = strdup(title);
    w->artist = strdup(""); w->cover = strdup("");
    md5(w->key, (const char *const[]){a, "/", b, "/", c, NULL});
    tsearch(w, &s->by_path, by_path);
    return s->all[s->count++] = w;
}
static bool among(const char *all, const char *one) {
    char word[20];
    return *one && (size_t)snprintf(word, sizeof(word), " %s ", one) < sizeof(word) && strcasestr(all, word);
}
static bool plays(const char *kind) { return among(" flac mp3 aac m4a m4b ogg oga opus wav aiff aif aifc ape wv ", kind); }
static bool is_video(const char *kind) { return among(" mp4 m4v mov mkv webm avi ", kind); }
/* The cover beside the songs, for those that carry none inside. */
static void want_cover(sync_job *s, const char *id, const char *folder) {
    char *path;
    if (!*id || asprintf(&path, "%s/cover.jpg", folder) < 0) return;
    if (at_path(s, false, path)) { free(path); return; }
    wanted *w = add(s, A_COVER, false, path, "", "cover", id, "");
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
        && asprintf(&path, "%s/%s%s.%s", *folder, number, name, kind) > 0 && at_path(s, false, path)) {
        md5(mark, (const char *const[]){one->id, NULL});       /* two songs of one name: the later one gets a mark of its own */
        free(path);
        if (asprintf(&path, "%s/%s%s (%.6s).%s", *folder, number, name, mark, kind) < 0) path = NULL;
    }
    free(artist); free(album); free(name);
    return path;
}
/* The same song or video can be chosen in several ways. */
static wanted *at_id(sync_job *s, const char *id) {
    void *had = tfind(&(wanted){.id = (char *)id}, &s->by_id, by_id);
    return had ? *(wanted **)had : NULL;
}
static const wanted *want_song(sync_job *s, const song *one) {
    wanted *w = at_id(s, one->id);
    if (w) return w;
    int mp3 = s->quality ? s->quality : plays(one->kind) ? 0 : 320;
    char quality[12], size[24] = "", *folder, *path = path_of(s, one, mp3 ? "mp3" : one->kind, &folder);
    snprintf(quality, sizeof(quality), "%d", mp3);
    if (one->size > 0) snprintf(size, sizeof(size), "%lld", (long long)one->size);
    w = path ? add(s, A_SONG, false, path, *one->title ? one->title : "Unknown", one->id, quality, size) : NULL;
    if (w) {
        w->id = strdup(one->id); w->kbits = mp3;
        w->size = mp3 ? 0 : one->size;
        w->ms = one->ms;
        free(w->artist); free(w->cover);
        w->artist = strdup(one->artist); w->cover = strdup(one->cover);
        tsearch(w, &s->by_id, by_id);
        want_cover(s, one->cover, folder);
    }
    free(folder);
    return w;
}
/* The playlist `text`, under a name that is not taken. */
static void want_playlist(sync_job *s, const char *name, char *text) {
    char mark[33], *path = NULL, *safe = y2_music_name(name);
    if (safe && asprintf(&path, "%s/%s/Playlists/%s.m3u8", s->storage, s->folder, safe) > 0 && at_path(s, false, path)) {
        md5(mark, (const char *const[]){text, NULL});
        free(path);
        if (asprintf(&path, "%s/%s/Playlists/%s (%.6s).m3u8", s->storage, s->folder, safe, mark) < 0) path = NULL;
    }
    wanted *w = path ? add(s, A_PLAYLIST, false, path, name, "list", text, "") : NULL;
    if (w) w->text = text; else free(text);
    free(safe);
}

/* ---- Videos ---- */

#define FILE_MAX 4000000000          /* a card with FAT32 takes no file of 4 GB */
/* The player shows it as it is (docs/VIDEO.md of Y2Linux), and it isn't much larger than it has to be. */
static bool fits(const sync_job *s, const video *v) {
    return is_video(v->kind) && among(" h264 mpeg4 ", v->picture) && among(" aac mp3 ac3 flac opus vorbis alac ", v->sound) && v->simple
           && !v->other_sound && v->width <= 1280 && v->height <= 720 && v->kbits > 0 && v->kbits <= s->videos.original_kbits
           && v->size > 0 && v->size < FILE_MAX;
}
/* "Show S01E02 Title" or "Movie (2019)", and its folder; both to free(). */
static char *video_name(const sync_job *s, const video *v, char **folder) {
    char *name = NULL, *show = y2_music_name(v->show), *safe = NULL, number[24] = "";
    if (v->episode > 0) snprintf(number, sizeof(number), " S%02dE%02d", v->season, v->episode);
    /* A file without more on the server is named after the show as well. */
    const char *title = *number && !strncasecmp(v->title, v->show, strlen(v->show)) ? "" : v->title;
    int length = *v->show ? asprintf(&name, "%s%s%s%s", v->show, number, *title ? " " : "", title)
                 : v->year > 0 ? asprintf(&name, "%s (%d)", v->title, v->year) : asprintf(&name, "%s", v->title);
    if (length >= 0) { safe = y2_music_name(name); free(name); }
    length = *v->show ? asprintf(folder, "%s/%s/Shows/%s", s->storage, s->folder, show ? show : "Show")
                      : asprintf(folder, "%s/%s/Movies", s->storage, s->folder);
    if (length < 0) *folder = NULL;
    free(show);
    return safe;
}
/* What belongs to a video has its name: its picture and its subtitles. */
static void want_beside(sync_job *s, const wanted *film, what is, const char *id, int track, const char *kind) {
    char *path, number[12];
    if (asprintf(&path, "%.*s.%s", (int)(strrchr(film->path, '.') - film->path), film->path, kind) < 0) return;
    snprintf(number, sizeof(number), "%d", track);
    wanted *w = add(s, is, true, path, "", kind, id, number);
    if (w) { w->id = strdup(id); w->track = track; }
}
static void want_video(sync_job *s, const video *v) {
    if (!*v->id || at_id(s, v->id)) return;
    int kbits = fits(s, v) ? 0 : s->videos.kbits;
    const char *kind = kbits ? "mp4" : v->kind;
    char quality[32], size[24], mark[33], *folder, *path = NULL, *name = video_name(s, v, &folder);
    /* Another sound or a smaller size: another file. */
    snprintf(quality, sizeof(quality), "%d %d", kbits, kbits ? v->sound_track : -1);
    snprintf(size, sizeof(size), "%lld", (long long)v->size);
    md5(mark, (const char *const[]){v->id, NULL});
    if (name && folder && asprintf(&path, "%s/%s.%s", folder, name, kind) < 0) path = NULL;
    if (path && at_path(s, true, path)) {
        free(path);
        if (asprintf(&path, "%s/%s (%.6s).%s", folder, name, mark, kind) < 0) path = NULL;
    }
    wanted *w = path ? add(s, A_VIDEO, true, path, *v->title ? v->title : name, v->id, quality, size) : NULL;
    if (w) {
        w->id = strdup(v->id); w->kbits = kbits; w->track = v->sound_track; w->ms = v->ms;
        w->size = kbits ? 0 : v->size;
        free(w->artist); free(w->cover);
        w->artist = strdup(v->show); w->cover = strdup(v->cover);
        tsearch(w, &s->by_id, by_id);
        if (*v->cover) want_beside(s, w, A_COVER, v->cover, 0, "jpg");
        if (v->subtitles >= 0) want_beside(s, w, SUBTITLES, v->id, v->subtitles, "srt");
    }
    free(folder); free(name);
}

/* ---- All of what was chosen ---- */

typedef struct { sync_job *s; FILE *playlist; } taking;
static void take(void *with, const song *one) {
    taking *to = with;
    const wanted *w = *one->id ? want_song(to->s, one) : NULL;
    /* From Playlists/ up to the server's folder, and down to the song: it works on any storage and computer. */
    if (w && one->in_playlist) fprintf(to->playlist, "../%s\n", w->path + strlen(to->s->storage) + strlen(to->s->folder) + 2);
}
static const char *want_songs(sync_job *s, group g, const char *id, const char *playlist) {
    char *text = NULL;
    size_t size = 0;
    taking to = {.s = s, .playlist = open_memstream(&text, &size)};
    if (!to.playlist) return NO_MEMORY;
    const char *problem = s->kind->songs(s->p, s->from, g, id, take, &to);
    fclose(to.playlist);
    if (size && !problem && playlist) want_playlist(s, playlist, text); else free(text);
    return problem;
}
/* "The next 3 unwatched" begin after the last one that was watched: who began in season 2 doesn't want season 1. */
typedef struct { sync_job *s; int next, number, seen, taken; } watching;
static void find_last(void *with, const video *v) {
    watching *to = with;
    to->number++;
    if (v->seen && v->season) to->seen = to->number;
}
static void take_next(void *with, const video *v) {
    watching *to = with;
    to->number++;
    if (to->next && (to->number <= to->seen || !v->season || v->seen || to->taken == to->next)) return;
    to->taken++;
    want_video(to->s, v);
}
static const char *want_videos(sync_job *s, group g, const entry *one) {
    watching to = {.s = s, .next = g == SHOWS ? one->next : 0};
    const char *problem = to.next ? s->kind->videos(s->p, s->from, g, one->id, find_last, &to) : NULL;
    to.number = 0;
    s->watched = s->watched || to.next;
    return problem ? problem : s->kind->videos(s->p, s->from, g, one->id, take_next, &to);
}
const char *sync_want(sync_job *s, group g, const entry *one, const char *playlist) {
    const char *problem = g < MOVIES ? want_songs(s, g, one->id, playlist) : s->kind->videos ? want_videos(s, g, one) : NULL;
    return problem == GONE ? NULL : problem;
}

/* ---- What is there ---- */

#define VIDEO "video:"               /* before the path of one in the folder for videos */
/* "key path" lines: what was loaded as what. What is there under its name and key hasn't changed; one that nothing is
 * known of (the app was removed, the player went off) is the same when its size is. */
static void compare_index(sync_job *s) {
    char *index = y2_load(s->p, s->index, NULL);
    for (char *line = index, *end; line && strlen(line) > 33 && (end = strchr(line, '\n')); line = end + 1) {
        *end = 0;
        bool video = !strncmp(line + 33, VIDEO, strlen(VIDEO));
        wanted *w = at_path(s, video, line + 33 + (video ? strlen(VIDEO) : 0));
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
static const char *kind_of(const char *path) { const char *dot = strrchr(path, '.'); return dot ? dot + 1 : ""; }
static void note_held(sync_job *s, y2_music_file *file, bool video, bool here) {
    if (!in_folder(s, file->path)) { s->files += here; return; }
    wanted *w = at_path(s, video, file->path);
    if (w) { w->there = true; w->held = file->size; return; }
    s->old[s->old_count++] = (old_file){file, video};
    s->old_size += file->size;
    s->old_songs += !video && plays(kind_of(file->path));
    s->old_videos += video && is_video(kind_of(file->path));
}
/* What there is to load for it, about, when the server converts it. */
static int64_t work_of(const wanted *w) {
    if (w->size > 0) return w->size;
    if (w->is == A_SONG) return w->ms ? w->ms * w->kbits / 8 : 5 << 20;
    if (w->is == A_VIDEO) return w->ms ? w->ms * w->kbits / 8 : 500 << 20;
    return 50 << 10;
}
static bool counts(const wanted *w) { return w->is == A_SONG || w->is == A_VIDEO; }
const char *sync_compare(sync_job *s) {
    y2_storage storages[2];
    int held[4] = {0}, count = y2_music_storages(s->p, storages), files = 0;
    bool there = false;
    if (count < 0) return y2_music_problem(errno);
    for (int i = 0; i < count; i++) {
        held[2 * i] = y2_music_list(s->p, storages[i].id, &s->held[2 * i]);
        held[2 * i + 1] = held[2 * i] < 0 ? -1 : y2_video_list(s->p, storages[i].id, &s->held[2 * i + 1]);
        if (held[2 * i + 1] < 0) return y2_music_problem(errno);
        files += held[2 * i] + held[2 * i + 1];
        if (strcmp(storages[i].id, s->storage)) continue;
        there = true;
        if (storages[i].problem) return storages[i].problem;
    }
    if (!there) return y2_music_problem(ENODEV);
    s->old = malloc((size_t)(files + 1) * sizeof(*s->old));
    if (!s->old) return NO_MEMORY;
    for (int i = 0; i < 2 * count; i++)
        for (int k = 0; k < held[i]; k++) note_held(s, &s->held[i][k], i % 2, !strcmp(storages[i / 2].id, s->storage));
    compare_index(s);
    s->files += s->count;
    for (int i = 0; i < s->count; i++) {
        const wanted *w = s->all[i];
        if (w->there) continue;
        s->missing += counts(w);
        s->missing_size += work_of(w);
    }
    return NULL;
}
int sync_remove_old(sync_job *s) {
    for (int i = 0; i < s->old_count; i++) {
        const old_file *old = &s->old[i];
        if ((old->video ? y2_video_remove : y2_music_remove)(s->p, old->file->path) && errno != ENOENT) return -1;
    }
    return 0;
}
int sync_there(const sync_job *s, what is) {
    int count = 0;
    for (int i = 0; i < s->count; i++) count += s->all[i]->is == is && s->all[i]->there;
    return count;
}

/* ---- Loading ---- */

static void save_index(const sync_job *s) {
    char *text = NULL;
    size_t size = 0;
    FILE *to = open_memstream(&text, &size);
    for (int i = 0; to && i < s->count; i++)
        if (s->all[i]->there) fprintf(to, "%s %s%s\n", s->all[i]->key, s->all[i]->video ? VIDEO : "", s->all[i]->path);
    if (to && !fclose(to)) y2_save(s->p, s->index, text, size);
    free(text);
}
typedef struct {
    const sync_job *s;
    const wanted *w;
    int done;
    int64_t before;                  /* of `missing_size`: what came before this one */
    bool stopped;
    mp3_length heard;
    mp4_length shown;
} step;
static bool go_on(void *with, int64_t have, int64_t all) {
    step *at = with;
    int64_t work = work_of(at->w), total = at->s->missing_size;
    int64_t part = all > 0 ? have * 1000 / all : have * 1000 / work;
    int64_t done = at->before + work * (part > 990 ? 990 : part) / 1000;
    at->stopped = !at->s->show(at->s->with, at->w, at->done, at->s->missing, total > 0 ? (int)(done * 1000 / total) : 0);
    return !at->stopped;
}
/* What the server converts has no known size; whether it came whole shows in how long it plays. */
static void look(void *with, const char *data, size_t size) {
    step *at = with;
    if (at->w->is == A_VIDEO) mp4_take(&at->shown, data, size); else mp3_take(&at->heard, data, size);
}
static bool whole(void *with) {
    step *at = with;
    if (at->w->is == A_VIDEO) return mp4_whole(&at->shown, (double)at->w->ms);
    return at->heard.ms + 3000 >= (double)at->w->ms * 0.98;
}
static int load_from(step *at, const char *address) {
    char text[700];
    at->s->kind->header(at->s->from, text, sizeof(text));
    const char *const headers[] = {text, NULL};
    bool listen = at->w->kbits && at->w->ms;
    at->heard = (mp3_length){0}; at->shown = (mp4_length){0};
    const y2_music_check check = {.go_on = go_on, .look = listen ? look : NULL, .whole = listen ? whole : NULL, .with = at};
    int status = (at->w->video ? y2_video_load : y2_music_load_checked)(at->s->p, address, *text ? headers : NULL, at->w->path, &check);
    int error = errno;
    mp4_free(&at->shown);
    errno = error;
    return status;
}
/* `other_way`: the first address was refused. NULL: there is no such. */
static char *address_of(const sync_job *s, const wanted *w, bool other_way) {
    if (w->is == A_SONG) return s->kind->song(s->from, w->id, w->kbits, other_way);
    if (w->is == A_VIDEO) return s->kind->video(s->from, w->id, w->track, w->kbits, other_way);
    if (other_way) return NULL;
    return w->is == SUBTITLES ? s->kind->subtitles(s->from, w->id, w->track) : s->kind->cover(s->from, w->id, 600);
}
/* The status of the server, or -1 with errno set. */
static int load_one(step *at) {
    const sync_job *s = at->s;
    const wanted *w = at->w;
    if (w->is == A_PLAYLIST) {
        y2_music *file = y2_music_add(s->p, w->path, (int64_t)strlen(w->text));
        if (!file) return -1;
        if (y2_music_write(file, w->text, strlen(w->text))) { y2_music_drop(file); return -1; }
        return y2_music_keep(file) ? -1 : 200;
    }
    char *address = address_of(s, w, false);
    int status = address ? load_from(at, address) : -1, error = errno;
    free(address);
    if (((status > 400 && status != 401) || (status < 0 && error == EBADMSG)) && (address = address_of(s, w, true))) {
        status = load_from(at, address);
        error = errno;
        free(address);
    }
    errno = error;
    return status;
}
static const char *why_not(int status, int error) {
    if (status == 404) return "The server no longer has it.";
    if (status > 0) return "The server didn't give it.";
    if (error == EFBIG) return "It is too large for this SD card.";
    return error == EBADMSG ? "It didn't come whole." : error == EIO ? "The connection broke." : "It couldn't be saved.";
}
static bool storage_is_out(int error) {
    return error == ENOSPC || error == ENODEV || error == EROFS || error == EBUSY || error == EAGAIN || error == EACCES;
}
/* NULL to go on with the next one, or why it has to stop; "" when the owner did it. */
static const char *why_stop(const step *at, int status, int error) {
    if (status == 401) return SIGN_IN_AGAIN;
    if (at->stopped || error == ECANCELED) return "";
    if (status < 0 && storage_is_out(error)) return y2_music_problem(error);
    /* One the server can't give, or no server any more? */
    if (status < 0 && error == EIO && !at->s->kind->answers(at->s->p, at->s->from)) return "Lost connection to the server.";
    return NULL;
}
const char *sync_load(sync_job *s, came *c) {
    static const int pauses[] = {2, 5, 10};
    const char *why = NULL;
    int64_t before = 0;
    *c = (came){0};
    save_index(s);                       /* without what is to be replaced */
    for (int i = 0; !why && i < s->count; i++) {
        wanted *w = s->all[i];
        step at = {.s = s, .w = w, .done = c->songs + c->videos + c->failed, .before = before};
        if (w->there) continue;
        int status = load_one(&at), error = errno;
        for (int again = 0; status < 0 && error == EIO && !at.stopped && again < 3; again++) {
            for (int64_t until = y2_ms() + pauses[again] * 1000; !at.stopped && y2_ms() < until; poll(NULL, 0, 100)) go_on(&at, 0, 0);
            if (!at.stopped) { status = load_one(&at); error = errno; }
        }
        before += work_of(w);
        w->there = status == 200;
        if (w->there) {
            c->songs += w->is == A_SONG; c->videos += w->is == A_VIDEO;
            if (w->is == A_VIDEO || (w->is == A_SONG && c->songs % 10 == 0)) save_index(s);
            continue;
        }
        why = why_stop(&at, status, error);
        if (why || !counts(w)) continue;
        if (!c->failed++) { snprintf(s->failed, sizeof(s->failed), "%s", w->title); s->why_failed = why_not(status, error); }
    }
    save_index(s);
    return why;
}

int64_t sync_size(sync_job *s) {
    int64_t size = 0;
    for (int video = 0; video < 2; video++) {
        y2_music_file *files = NULL;
        int count = (video ? y2_video_list : y2_music_list)(s->p, s->storage, &files);
        for (int i = 0; i < count; i++) if (in_folder(s, files[i].path)) size += files[i].size;
        free(files);
        if (count < 0) return -1;
    }
    return size;
}

static void leave(void *node) { (void)node; }
void sync_free(sync_job *s) {
    tdestroy(s->by_path, leave); tdestroy(s->by_id, leave);
    for (int i = 0; i < s->count; i++) {
        wanted *w = s->all[i];
        free(w->path); free(w->id); free(w->text); free(w->title); free(w->artist); free(w->cover); free(w);
    }
    for (int i = 0; i < 4; i++) free(s->held[i]);
    free(s->all); free(s->old);
    *s = (sync_job){0};
}
