/* Media Sync: music from the owner's own servers onto the player. The start page, a server's page and the sync are here; adding
 * a server is in connect.c, choosing in choose.c, loading in sync.c, and what belongs to one service in services/.
 * SPDX-License-Identifier: MIT */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "app.h"
#include "sync.h"
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static const int qualities[] = {0, 320, 192, 128};
static const char *const quality_names[] = {"Original", "MP3 320", "MP3 192", "MP3 128"};
#define QUALITIES (int)(sizeof(qualities) / sizeof(*qualities))
#define FILES_MAX 18000              /* the player lists 20 000 files and folders of an app on each storage */

bool answered(app *a, int answer) {
    if (answer == Y2_MUST_END) a->end = true;
    return answer >= 0;
}
bool say(app *a, const char *title, const char *text) { return answered(a, y2_message(a->p, title, text)); }
static const char *plural(int count) { return count == 1 ? "" : "s"; }

/* ---- The sync ---- */

typedef struct { app *a; const char *name; int64_t drawn; bool stopped; } progress;

/* False when the owner wants to stop, or has to. */
static bool goes_on(progress *at) {
    for (y2_event e; !at->stopped && (e = y2_wait(at->a->p, 0)).kind != Y2_NOTHING;) {
        if (e.kind == Y2_END) at->a->end = true;             /* it comes again and again */
        if (e.kind == Y2_END || (e.kind == Y2_RELEASED && e.button == Y2_BACK)) at->stopped = true;
        if (e.kind == Y2_REDRAW) at->drawn = 0;
    }
    return !at->stopped;
}
static bool show(void *with, const char *title, int done, int missing, int part) {
    progress *at = with;
    char text[300];
    if (!goes_on(at)) return false;
    if (!y2_lit(at->a->p) || y2_ms() - at->drawn < 250) return true;
    at->drawn = y2_ms();
    snprintf(text, sizeof(text), "%d of %d  %s", done < missing ? done + 1 : missing, missing, title);
    /* The bar is the whole sync: a song that the server converts has no known size. */
    y2_working(at->a->p, text, missing ? (done * 100 + (part > 0 ? part : 0)) / missing : -1);
    return true;
}
/* Ask the server for everything chosen. NULL, what is wrong, or "" when it was stopped. */
static const char *gather(progress *at, const server *s, sync_job *job) {
    int all = 0, done = 0;
    group g;
    entry one;
    char text[160], playlist[320];
    for (int i = 0; i < GROUPS; i++) all += chosen_count(s, (group)i);
    for (const char *line = s->chosen; next_chosen(&line, &g, &one); done++) {
        snprintf(text, sizeof(text), "%s: reading %d of %d", s->name, done + 1, all);
        y2_working(at->a->p, text, done * 100 / all);
        bool favorites = !strcmp(one.id, FAVORITES);
        snprintf(playlist, sizeof(playlist), "%s%s", favorites ? s->name : one.name, favorites ? " Favorites" : "");
        const char *problem = sync_want(job, g, one.id, g == PLAYLISTS ? playlist : NULL);
        if (problem) return problem;
        if (!goes_on(at)) return "";
    }
    return NULL;
}
/* What is there and nobody wants: ask, then remove. False to stop here. */
static bool clear_old(app *a, const server *s, sync_job *job) {
    char text[200], size[24];
    if (!job->old_count) return true;
    y2_size_text(job->old_size, size, sizeof(size));
    snprintf(text, sizeof(text), "%d file%s (%s) of %s", job->old_count, plural(job->old_count), size, s->name);
    int answer = y2_menu(a->p, text, (const y2_item[]){{"Keep", NULL}, {"Remove", "Not selected now"}}, 2, 0);
    if (!answered(a, answer)) return false;
    if (!answer) return true;
    y2_working(a->p, "Removing…", -1);
    return sync_remove_old(job) >= 0 || (say(a, "Not removed", y2_music_problem(errno)), false);
}
static bool room_for_all(app *a, const sync_job *job) {
    y2_storage there[2];
    char text[200], need[24], free[24];
    if (job->files > FILES_MAX) {
        say(a, "Too many songs", "The player can keep about 15,000 synced songs on each storage. Choose fewer.");
        return false;
    }
    for (int i = y2_music_storages(a->p, there); i-- > 0;) {
        if (strcmp(there[i].id, job->storage) || there[i].free >= job->missing_size) continue;
        y2_size_text(job->missing_size, need, sizeof(need)); y2_size_text(there[i].free, free, sizeof(free));
        snprintf(text, sizeof(text), "These songs need %s. You have %s free. Sync as many as will fit?", need, free);
        return answered(a, y2_confirm(a->p, there[i].name, text, "Sync what fits")) && !a->end;
    }
    return true;
}
/* Sync one server; what came of it into `said`. True when all went well. */
static bool sync_server(app *a, server *s, char *said, size_t size, int *new) {
    char index[40];
    progress at = {.a = a, .name = s->name};
    sync_job job = {.p = a->p, .kind = s->kind, .from = &s->at, .storage = a->storage, .folder = s->folder, .index = file_of(s, "index", index),
                    .quality = qualities[a->quality], .show = show, .with = &at};
    int loaded = 0, failed = 0;
    y2_keep_awake(a->p, true);           /* the screen may go dark meanwhile */
    const char *problem = s->kind->answers(a->p, &s->at) ? gather(&at, s, &job) : NO_ANSWER;
    if (!problem) problem = sync_compare(&job);
    if (!problem && !(clear_old(a, s, &job) && room_for_all(a, &job))) problem = "";
    if (!problem) {
        problem = sync_load(&job, &loaded, &failed);
        int there = 0;
        for (int i = 0; i < job.count; i++) there += job.all[i]->song && job.all[i]->there;
        s->songs = there;
        save_servers(a);
    }
    y2_keep_awake(a->p, false);
    int used = snprintf(said, size, "%s: ", s->name);
    if (problem && *problem) snprintf(said + used, size - (size_t)used, "%s", problem);
    else if (problem && !loaded) snprintf(said + used, size - (size_t)used, "Stopped.");
    else {
        used += snprintf(said + used, size - (size_t)used, "%d new, %d in total.", loaded, s->songs);
        if (failed) snprintf(said + used, size - (size_t)used, " %d didn't come. The next sync tries again.", failed);
    }
    *new += loaded;
    sync_free(&job);
    return !problem && !failed;
}
static bool anything_to_do(const server *s) { return s->kind && (*s->chosen || s->songs > 0); }
/* `only`, or all servers. */
static void sync_page(app *a, server *only) {
    char text[2400] = "";
    size_t used = 0;
    int tried = 0, new = 0;
    bool good = true;
    if (!*a->storage) {
        if (!answered(a, y2_choose_storage(a->p, "Where should music be saved?", a->storage))) return;
        save_settings(a);
    }
    for (int i = 0; i < a->count && !a->end; i++) {
        server *s = a->all[i];
        char said[400];
        if ((only && s != only) || !anything_to_do(s)) continue;
        good = sync_server(a, s, said, sizeof(said), &new) && good;
        tried++;
        if (used < sizeof(text)) used += (size_t)snprintf(text + used, sizeof(text) - used, "%s\n", said);
    }
    if (a->end) return;
    if (!tried) { say(a, "Sync", "Nothing is selected yet. Open a server and choose playlists, artists or albums."); return; }
    if (new && used < sizeof(text)) snprintf(text + used, sizeof(text) - used, "\nYou find the music in Reborn when you leave this app.");
    say(a, good ? "Sync complete" : "Sync not complete", text);
}

/* ---- A server ---- */

/* True when it is gone. */
static bool remove_page(app *a, server *s) {
    int answer = y2_menu(a->p, s->name, (const y2_item[]){{"Cancel", NULL}, {"Remove, keep its music", NULL}, {"Remove with its music", NULL}}, 3, 0);
    if (!answered(a, answer) || !answer) return false;
    if (answer == 2) {
        /* Nothing is wanted, so all in its folder is old. */
        sync_job job = {.p = a->p, .storage = *a->storage ? a->storage : "internal", .folder = s->folder, .index = "none"};
        y2_working(a->p, "Removing…", -1);
        const char *problem = sync_compare(&job);
        bool good = !problem && sync_remove_old(&job) >= 0;
        if (!good) { say(a, "Not removed", problem ? problem : y2_music_problem(errno)); sync_free(&job); return false; }
        sync_free(&job);
    }
    y2_working(a->p, "Signing out…", -1);
    if (s->kind && s->kind->sign_out) s->kind->sign_out(a->p, &s->at);
    drop_server(a, s);
    return true;
}
static void sign_in_again(app *a, server *s) {
    account at = s->at;
    if (!sign_in_page(a, s->kind, &at)) return;
    s->at = at;
    save_servers(a);
    say(a, "Signed in", s->name);
}
static void server_page(app *a, server *s) {
    static const char *const names[GROUPS] = {"Playlists", "Artists", "Albums"};
    char notes[GROUPS][24];
    for (int row = s->songs < 0 ? 1 : 0; !a->end;) {
        y2_item items[] = {{"Sync now", NULL}, {names[0], notes[0]}, {names[1], notes[1]}, {names[2], notes[2]}, {"Signed in as", s->at.user},
                           {"Remove server", NULL}};
        for (int i = 0; i < GROUPS; i++) snprintf(notes[i], sizeof(notes[i]), "%d selected", chosen_count(s, (group)i));
        if (!*s->at.user) items[4] = (y2_item){"Sign in again", NULL};
        row = y2_menu(a->p, s->name, items, 6, row);
        if (!answered(a, row)) return;
        if (row == 0) sync_page(a, s);
        else if (row <= GROUPS) choose_page(a, s, (group)(row - 1));
        else if (row == 4) sign_in_again(a, s);
        else if (remove_page(a, s)) return;
    }
}

/* ---- The start page ---- */

static void start_page(app *a) {
    for (int row = 0; !a->end;) {
        y2_item items[SERVERS + 4];
        char notes[SERVERS][32];
        int n = 0;
        items[n++] = (y2_item){"Sync all", NULL};
        for (int i = 0; i < a->count; i++) {
            const server *s = a->all[i];
            if (s->songs < 0) snprintf(notes[i], sizeof(notes[i]), "Not synced");
            else snprintf(notes[i], sizeof(notes[i]), "%d song%s", s->songs, plural(s->songs));
            items[n++] = (y2_item){s->name, s->kind ? notes[i] : "Update this app"};
        }
        items[n++] = (y2_item){"Add server", NULL};
        items[n++] = (y2_item){"Save location", !*a->storage ? "Not selected" : strcmp(a->storage, "sd") ? "Internal" : "SD card"};
        items[n++] = (y2_item){"Audio format", quality_names[a->quality]};
        row = y2_menu(a->p, "Media Sync", items, n, row);
        if (!answered(a, row)) return;
        if (row == 0) sync_page(a, NULL);
        else if (row <= a->count) { if (a->all[row - 1]->kind) server_page(a, a->all[row - 1]); }
        else if (row == n - 3) {
            int before = a->count;
            add_page(a);
            if (a->count > before) server_page(a, a->all[before]);
        } else if (row == n - 2) { if (answered(a, y2_choose_storage(a->p, "Where should music be saved?", a->storage))) save_settings(a); }
        else { a->quality = (a->quality + 1) % QUALITIES; save_settings(a); }
    }
}

int main(void) {
    app a = {.p = y2_open()};
    if (!a.p) { perror("y2_open"); return 1; }
    if (!load_all(&a)) { perror("load"); return 1; }
    if (a.quality < 0 || a.quality >= QUALITIES) a.quality = 0;
    if (!a.count) add_page(&a);
    if (a.count == 1 && a.all[0]->songs < 0 && a.all[0]->kind && !a.end) server_page(&a, a.all[0]);
    if (!a.end && a.count) start_page(&a);
    for (int i = 0; i < a.count; i++) { free(a.all[i]->chosen); free(a.all[i]); }
    y2_close(a.p);
    return 0;
}
