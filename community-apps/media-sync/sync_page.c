/* A sync as the owner sees it: reading the lists, the songs coming in, questions, and what came of it. The work is in sync.c.
 * SPDX-License-Identifier: MIT */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "app.h"
#include "covers.h"
#include "sync.h"
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#define FILES_MAX 18000              /* the player lists 20 000 files and folders of an app on each storage */
#define COVER 136

/* What came of one server. */
typedef struct {
    const server *s;
    bool good, stopped;              /* stopped: the owner did it */
    came new;
    char text[300];                  /* "12 songs", or what went wrong */
} outcome;
typedef struct {
    app *a;
    const server *const *turn;       /* the servers of this sync, this one first */
    int left;                        /* how many */
    bool stopped;
    int64_t drawn, began;            /* when its songs began to come */
} progress;

/* False when the owner wants to stop, or has to. */
static bool goes_on(progress *at) {
    for (y2_event e; !at->stopped && (e = y2_wait(at->a->p, 0)).kind != Y2_NOTHING;) {
        if (e.kind == Y2_END) at->a->end = true;             /* it comes again and again */
        if (e.kind == Y2_END || (e.kind == Y2_RELEASED && e.button == Y2_BACK) || (e.kind == Y2_PRESSED && e.button == Y2_SELECT)) at->stopped = true;
        if (e.kind == Y2_REDRAW) at->drawn = 0;
    }
    return !at->stopped;
}

/* ---- While it loads ---- */

/* `part` of 1000 is done. Nothing until it can be told. */
static void time_left(const progress *at, int part, char *text, size_t size) {
    int64_t took = y2_ms() - at->began;
    *text = 0;
    if (took < 15000 || part < 20) return;
    int minutes = (int)(took * (1000 - part) / part / 60000);
    if (minutes < 1) snprintf(text, size, "Less than a minute left");
    else if (minutes < 100) snprintf(text, size, "About %d min left", minutes + 1);
    else snprintf(text, size, "About %d h left", (minutes + 30) / 60);
}
/* One line of the card with the servers. */
static void turn_line(y2_program *p, int y, const server *s, int part, const char *said) {
    y2_tile(p, Y2_ICON_SERVER, 30, y, 26, 8, colour_of(s));
    y2_write(p, 68, y + 4, 140, s->name, Y2_S13, Y2_TEXT, Y2_LEFT);
    y2_bar(p, 216, y + 10, 130, 6, part);
    y2_write(p, 356, y + 4, 92, said, Y2_R13, Y2_MUTED, Y2_RIGHT);
}
static bool show(void *with, const wanted *w, int done, int missing, int all) {
    progress *at = with;
    y2_program *p = at->a->p;
    const server *s = *at->turn;
    char count[40], left[40];
    if (!goes_on(at)) return false;
    if (!y2_lit(p) || (y2_ms() - at->drawn < 500 && !cover_came())) return true;
    at->drawn = y2_ms();
    int y = at->left > 1 ? 54 : 82;
    snprintf(count, sizeof(count), "%d of %d", done < missing ? done + 1 : missing, missing);
    time_left(at, all, left, sizeof(left));
    y2_page(p, "Syncing", false);
    draw_cover(p, cover_get(p, s->kind, &s->at, w->cover ? w->cover : "", COVER, COVER), 24, y, COVER, COVER, 12, w->video ? Y2_ICON_VIDEO : Y2_ICON_SONG);
    y2_write(p, 180, y + 6, 276, s->name, Y2_R13, Y2_MUTED, Y2_LEFT);
    y2_write(p, 180, y + 26, 276, w->title, Y2_S20, Y2_TEXT, Y2_LEFT);
    y2_write(p, 180, y + 56, 276, w->artist ? w->artist : "", Y2_R13, Y2_MUTED, Y2_LEFT);
    y2_bar(p, 180, y + 91, 276, 8, all);
    y2_write(p, 180, y + 107, 120, count, Y2_S13, Y2_TEXT, Y2_LEFT);
    y2_write(p, 300, y + 107, 156, left, Y2_R13, Y2_MUTED, Y2_RIGHT);
    if (at->left > 1) {
        y2_round(p, 16, 212, 448, 84, 16, Y2_GLASS_FAINT);
        turn_line(p, 221, s, all, count);
        y2_shade(p, 30, 253, 420, 1, 0x12FFFFFF);
        turn_line(p, 261, at->turn[1], 0, "Next");
    }
    y2_button(p, 16, 312, 92, "Stop", true);
    y2_write(p, 124, 320, 340, "The screen can turn off. Keep the app open.", Y2_R11, Y2_DIM, Y2_LEFT);
    y2_present(p);
    return true;
}

/* ---- Before it ---- */

/* Ask the server for everything chosen. NULL, what is wrong, or "" when it was stopped. */
static const char *gather(progress *at, sync_job *job) {
    const server *s = *at->turn;
    int all = 0, done = 0;
    group g;
    entry one;
    char text[160], playlist[320];
    for (int i = 0; i < GROUPS; i++) all += chosen_count(s, (group)i);
    /* Music first, whatever was chosen first: it is there sooner. */
    for (int turn = PLAYLISTS; turn < GROUPS; turn++) for (const char *line = s->chosen; next_chosen(&line, &g, &one);) {
        if (g != (group)turn) continue;
        snprintf(text, sizeof(text), "%s: Reading %d of %d", s->name, done + 1, all);
        y2_working(at->a->p, text, done++ * 100 / all);
        bool favorites = !strcmp(one.id, FAVORITES);
        snprintf(playlist, sizeof(playlist), "%s%s", favorites ? s->name : one.name, favorites ? " Favorites" : "");
        const char *problem = sync_want(job, g, &one, g == PLAYLISTS ? playlist : NULL);
        if (problem) return problem;
        if (!goes_on(at)) return "";
    }
    return NULL;
}
/* What is there and nobody wants: ask, then remove. False to stop here. */
static bool clear_old(app *a, const server *s, sync_job *job) {
    char title[60], text[300], size[24];
    int songs = job->old_songs, videos = job->old_videos, count = songs || videos ? songs + videos : job->old_count;
    const char *what = songs && videos ? "File" : songs ? "Song" : videos ? "Video" : "File";
    if (!job->old_count) return true;
    y2_size_text(job->old_size, size, sizeof(size));
    snprintf(title, sizeof(title), "Remove %d %s%s?", count, what, plural(count));
    snprintf(text, sizeof(text), "%s from %s %s on the player, but %snot chosen any more.", size, s->name, count == 1 ? "is" : "are",
             videos && job->watched ? "watched, or " : "");
    int answer = y2_question(a->p, title, text, "Keep", "Remove");
    if (!answered(a, answer)) return false;
    if (!answer) return true;
    y2_working(a->p, "Removing…", -1);
    return sync_remove_old(job) >= 0 || (say(a, "Not Removed", y2_music_problem(errno)), false);
}
static bool room_for_all(app *a, const sync_job *job) {
    y2_storage there;
    char text[200], need[24], free[24];
    if (job->files > FILES_MAX) {
        say(a, "Too Many Files", "The player can keep about 15,000 synced songs on each storage. Choose less.");
        return false;
    }
    if (!storage_of(a, &there) || there.free >= job->missing_size) return true;
    y2_size_text(job->missing_size, need, sizeof(need)); y2_size_text(there.free, free, sizeof(free));
    snprintf(text, sizeof(text), "This needs about %s. %s has %s free.", need, there.name, free);
    return says_yes(a, "Not Enough Space", text, "Cancel", "Sync What Fits");
}

/* ---- One server ---- */

static bool same_folder(const wanted *a, const wanted *b) {
    size_t length = (size_t)(strrchr(a->path, '/') - a->path);
    return !strncmp(a->path, b->path, length + 1) && !strchr(b->path + length + 1, '/');
}
/* Covers of its first albums, shows and movies for the start page. By folder: some servers have a cover of its own for every song. */
static void keep_art(progress *at, server *s, const sync_job *job) {
    const char *ids[ART];
    const wanted *from[ART];
    int count = 0;
    for (int i = 0; i < job->count && count < ART; i++) {
        const wanted *w = job->all[i];
        bool new = (w->is == A_SONG || w->is == A_VIDEO) && w->there && *w->cover;
        /* All movies are in one folder. */
        for (int k = 0; k < count; k++) new = new && ((w->is == A_VIDEO && !*w->artist) || !same_folder(from[k], w));
        if (new) { from[count] = w; ids[count++] = w->cover; }
    }
    for (int64_t until = y2_ms() + 4000; count && goes_on(at);) {
        bool waits = false;
        for (int i = 0; i < count; i++) {
            cover_get(at->a->p, s->kind, &s->at, ids[i], ART_SIDE, ART_SIDE);
            waits = waits || cover_waits(&s->at, ids[i], ART_SIDE, ART_SIDE);
        }
        if (!waits || y2_ms() > until) break;
        y2_event e = y2_wait(at->a->p, 50);
        if (e.kind == Y2_END) { at->a->end = at->stopped = true; }
    }
    for (int i = 0; i < ART; i++) { free(s->art[i]); s->art[i] = NULL; }
    for (int i = 0; i < count; i++) {
        size_t size = ART_SIDE * ART_SIDE * sizeof(uint32_t);
        const uint32_t *pixels = cover_get(at->a->p, s->kind, &s->at, ids[i], ART_SIDE, ART_SIDE);
        if (pixels && (s->art[i] = malloc(size))) memcpy(s->art[i], pixels, size);
    }
}
static void note_sync(progress *at, server *s, sync_job *job, bool loaded) {
    s->songs = sync_there(job, A_SONG);
    s->videos = sync_there(job, A_VIDEO);
    s->synced = time(NULL);
    int64_t size = sync_size(job);
    if (size >= 0) s->bytes = size;
    save_servers(at->a);
    if (!at->stopped && (loaded || !s->art[0])) keep_art(at, s, job);
    save_sync(at->a, s);
}
static void sync_server(progress *at, server *s, outcome *o) {
    static const int kbits[] = QUALITY_KBITS;
    static const video_quality videos[] = VIDEO_KBITS;
    char index[40], new[60];
    app *a = at->a;
    sync_job job = {.p = a->p, .kind = s->kind, .from = &s->at, .storage = a->storage, .folder = s->folder, .index = file_of(s, "index", index),
                    .quality = kbits[a->quality], .videos = videos[a->video_quality], .show = show, .with = at};
    y2_working(a->p, "Connecting…", -1);
    const char *problem = s->kind->answers(a->p, &s->at) ? gather(at, &job) : NO_ANSWER;
    if (!problem) problem = sync_compare(&job);
    if (!problem && !(clear_old(a, s, &job) && room_for_all(a, &job))) problem = "";
    *o = (outcome){.s = s};
    if (!problem) {
        at->began = y2_ms();
        problem = sync_load(&job, &o->new);
        note_sync(at, s, &job, o->new.songs || o->new.videos);
    }
    o->good = !problem && !o->new.failed;
    things(new, sizeof(new), o->new.songs, o->new.videos);
    o->stopped = problem && !*problem;
    if (problem && *problem) snprintf(o->text, sizeof(o->text), "%s", problem);
    else if (problem) snprintf(o->text, sizeof(o->text), "Stopped. New: %s", new);
    else if (o->new.failed > 1) snprintf(o->text, sizeof(o->text), "%d didn't come, such as %s.", o->new.failed, job.failed);
    else if (o->new.failed) snprintf(o->text, sizeof(o->text), "%s: %s", job.failed, job.why_failed);
    else if (o->new.songs || o->new.videos) snprintf(o->text, sizeof(o->text), "New: %s", new);
    else snprintf(o->text, sizeof(o->text), "Nothing new");
    sync_free(&job);
}

/* ---- After it ---- */

enum { CARDS = 2 };
static void draw_result(y2_program *p, const outcome *all, int count, int at, const char *again) {
    char title[80], text[120], on[60];
    came c = {0};
    int songs = 0, videos = 0, bad = 0;
    bool stopped = all[count - 1].stopped;
    for (int i = 0; i < count; i++) {
        c.songs += all[i].new.songs; c.videos += all[i].new.videos; c.failed += all[i].new.failed; bad += !all[i].good;
        songs += all[i].s->songs > 0 ? all[i].s->songs : 0;
        videos += all[i].s->videos;
    }
    int new = c.songs + c.videos;
    if (stopped) snprintf(title, sizeof(title), "Sync Stopped");
    else if (c.failed && new) snprintf(title, sizeof(title), "%d of %d Came", new, new + c.failed);
    else if (bad) snprintf(title, sizeof(title), "Sync Not Complete");
    else if (c.songs && c.videos) snprintf(title, sizeof(title), "%d New Song%s, %d Video%s", c.songs, plural(c.songs), c.videos, plural(c.videos));
    else if (new) snprintf(title, sizeof(title), "%d New %s%s", new, c.songs ? "Song" : "Video", plural(new));
    else snprintf(title, sizeof(title), "Everything Is Up to Date");
    things(on, sizeof(on), songs, videos);
    snprintf(text, sizeof(text), "%s on the player", on);
    y2_page(p, "", false);
    int shown = count < CARDS ? count : CARDS, cards = bad || count > 1 ? shown : 0, y = cards ? 28 + (CARDS - cards) * 24 : 72;
    y2_disc(p, 240, (float)y + 30, 30, bad ? Y2_TILE_GREY : Y2_BLUE);
    y2_draw_icon(p, stopped ? Y2_ICON_SYNC : bad ? Y2_ICON_WARNING : Y2_ICON_CHECK, 222, y + 12, 36, 0xFFFFFF);
    y2_write(p, 24, y + 70, 432, title, Y2_S20, Y2_TEXT, Y2_MIDDLE);
    y2_write(p, 24, y + 100, 432, text, Y2_R13, Y2_MUTED, Y2_MIDDLE);
    y += 130;
    for (int i = 0, drawn = 0; i < 2 * count && drawn < cards; i++) {
        const outcome *o = &all[i % count];
        if (o->good == (i < count)) continue;                /* what went wrong comes first */
        y2_round(p, 40, y + drawn * 58, 400, 52, 14, Y2_GLASS_FAINT);
        y2_write(p, 54, y + drawn * 58 + 6, 372, o->s->name, Y2_S13, Y2_TEXT, Y2_LEFT);
        y2_write(p, 54, y + drawn * 58 + 27, 372, o->text, Y2_R11, Y2_MUTED, Y2_LEFT);
        drawn++;
    }
    if (again) y2_button(p, 112, 302, 120, again, at == 0);
    y2_button(p, again ? 248 : 180, 302, 120, "Done", at == 1);
    y2_present(p);
}
/* True: once more. */
static bool result_page(app *a, const outcome *all, int count) {
    bool draw = true;
    const char *again = NULL;
    for (int i = 0; i < count; i++) if (!all[i].good) again = all[count - 1].stopped ? "Continue" : "Try Again";
    for (int at = 1;;) {
        if (draw) draw_result(a->p, all, count, at, again);
        y2_event e = y2_wait(a->p, -1);
        draw = e.kind == Y2_REDRAW;
        if (e.kind == Y2_END) a->end = true;
        if (e.kind == Y2_END || (e.kind == Y2_RELEASED && e.button == Y2_BACK)) return false;
        if (e.kind != Y2_PRESSED) continue;
        if (e.button == Y2_SELECT) return !at;
        if (again && (e.button == Y2_WHEEL_BACK || e.button == Y2_WHEEL_ON)) { at = e.button == Y2_WHEEL_ON; draw = true; }
    }
}

#define LOW 20                       /* percent */
/* A long sync on a battery that is almost empty ends in the middle. */
static bool battery_lasts(app *a) {
    bool charging;
    char text[100];
    int full = y2_battery(a->p, &charging);
    if (full < 0 || full >= LOW || charging) return true;
    snprintf(text, sizeof(text), "%d%% left. Connect the charger for a long sync.", full);
    return says_yes(a, "Low Battery", text, "Cancel", "Sync Anyway");
}
void sync_page(app *a, server *only) {
    server *turn[SERVERS];
    outcome all[SERVERS];
    int count = 0;
    for (int i = 0; i < a->count; i++) {
        server *s = a->all[i];
        if ((!only || s == only) && s->kind && (*s->chosen || s->songs > 0 || s->videos)) turn[count++] = s;
    }
    if (!count) { say(a, "Nothing Chosen Yet", "Open a server and choose what to bring to the player."); return; }
    if (!*a->storage) {
        if (!answered(a, y2_choose_storage(a->p, "Save To", a->storage))) return;
        save_settings(a);
    }
    if (!battery_lasts(a)) return;
    do {
        int done = 0;
        y2_keep_awake(a->p, true);       /* the screen may go dark meanwhile */
        for (bool stopped = false; done < count && !a->end && !stopped; done++) {
            progress at = {.a = a, .turn = (const server *const *)turn + done, .left = count - done};
            sync_server(&at, turn[done], &all[done]);
            stopped = at.stopped;
        }
        y2_keep_awake(a->p, false);
        count = done;                    /* what was stopped before its turn has nothing to tell */
    } while (!a->end && result_page(a, all, count));
}
