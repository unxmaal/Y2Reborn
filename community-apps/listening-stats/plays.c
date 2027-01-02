/* SPDX-License-Identifier: MIT */
#include "plays.h"
#include <stdlib.h>
#include <string.h>
#include <strings.h>

#define DAY 86400

const period periods[PERIODS] = {{"7 days", 7}, {"30 days", 30}, {"12 months", 365}, {"All time", 0}};

int day_of(int64_t at) { return (int)(at / DAY); }
int weekday_of(int day) { return (day + 3) % 7; }                 /* 1 January 1970 was a Thursday */
int hour_of(int64_t at) { return (int)(at % DAY / 3600); }

int month_of(int day) {
    /* Years that begin in March have their leap day at the end (Howard Hinnant's civil_from_days). */
    int z = day + 719468, era = z / 146097, in_era = z % 146097;
    int year = (in_era - in_era / 1460 + in_era / 36524 - in_era / 146096) / 365;
    int in_year = in_era - (365 * year + year / 4 - year / 100), month = (5 * in_year + 2) / 153;
    return (era * 400 + year) * 12 + month + 2;
}

/* The first play on `day` or later. */
static int find_day(const history *h, int day) {
    int low = 0, high = h->count;
    while (low < high) {
        int middle = (low + high) / 2;
        if (day_of(h->all[middle].at) < day) low = middle + 1; else high = middle;
    }
    return low;
}
span history_days(const history *h, int first, int last) {
    int from = find_day(h, first), to = find_day(h, last + 1);
    return (span){h->all + from, to > from ? to - from : 0};
}

/* ---- Who and what was played most ---- */

/* One play under one name; a play has several genres. */
typedef struct { const char *name, *artist; const play *play; } entry;
typedef struct { entry *all; int count, room; } entries;

static void add(entries *to, const char *name, const char *artist, const play *p) {
    if (!*name) return;
    if (to->count == to->room) {
        entry *more = realloc(to->all, (size_t)(to->room * 2 + 256) * sizeof(entry));
        if (!more) return;
        to->all = more;
        to->room = to->room * 2 + 256;
    }
    to->all[to->count++] = (entry){name, artist, p};
}

static bool belongs(const song *s, const part *to) {
    if (to->by == BY_ARTIST) return !strcasecmp(s->artist, to->name);
    if (to->by == BY_ALBUM) return !strcasecmp(s->album, to->name) && !strcasecmp(s->album_artist, to->artist);
    for (const char *one = s->genres; *one; one += strlen(one) + 1) if (!strcasecmp(one, to->name)) return true;
    return false;
}

static int by_name(const void *a, const void *b) {
    const entry *x = a, *y = b;
    int order = strcasecmp(x->name, y->name);
    if (!order) order = strcasecmp(x->artist, y->artist);
    return order ? order : (x->play > y->play) - (x->play < y->play);
}
static int by_plays(const void *a, const void *b) {
    const ranked *x = a, *y = b;
    if (x->plays != y->plays) return y->plays - x->plays;
    if (x->seconds != y->seconds) return x->seconds < y->seconds ? 1 : -1;
    int order = strcasecmp(x->name, y->name);
    return order ? order : strcasecmp(x->artist, y->artist);
}

/* The entries of one name added up. */
static int add_up(entries *from, ranked **out) {
    int found = 0;
    ranked *all = *out = malloc((size_t)(from->count + 1) * sizeof(ranked));
    if (!all || !from->count) return 0;
    qsort(from->all, (size_t)from->count, sizeof(entry), by_name);
    for (int i = 0; i < from->count; i++) {
        const entry *e = &from->all[i];
        if (!i || strcasecmp(e->name, e[-1].name) || strcasecmp(e->artist, e[-1].artist))
            all[found++] = (ranked){.name = e->name, .artist = e->artist, .first = e->play};
        ranked *r = &all[found - 1];
        r->last = e->play;
        r->plays++;
        r->seconds += e->play->seconds;
    }
    qsort(all, (size_t)found, sizeof(ranked), by_plays);
    return found;
}

int rank_plays(span plays, rank_by by, const part *only, ranked **out) {
    entries found = {0};
    for (const play *p = plays.all; p < plays.all + plays.count; p++) {
        const song *s = p->song;
        if (only && !belongs(s, only)) continue;
        if (by == BY_SONG) add(&found, s->title, s->artist, p);
        if (by == BY_ARTIST) add(&found, s->artist, "", p);
        if (by == BY_ALBUM) add(&found, s->album, s->album_artist, p);
        for (const char *one = by == BY_GENRE ? s->genres : ""; *one; one += strlen(one) + 1) add(&found, one, "", p);
    }
    int count = add_up(&found, out);
    free(found.all);
    return count;
}

/* ---- Sums ---- */

int64_t seconds_of(span plays) {
    int64_t all = 0;
    for (int i = 0; i < plays.count; i++) all += plays.all[i].seconds;
    return all;
}

void streaks_of(span plays, int today, int *longest, int *now) {
    int run = 0, before = -2;
    *longest = 0;
    for (int i = 0; i < plays.count; i++) {
        int day = day_of(plays.all[i].at);
        if (day == before) continue;
        run = day == before + 1 ? run + 1 : 1;
        before = day;
        if (run > *longest) *longest = run;
    }
    *now = before >= today - 1 ? run : 0;        /* today may still bring music */
}

int songs_heard(const history *h) {
    bool *heard = calloc((size_t)h->song_count + 1, 1);
    int count = 0;
    for (int i = 0; heard && i < h->count; i++) heard[h->all[i].song - h->songs] = true;
    for (int i = 0; heard && i < h->song_count; i++) count += heard[i] && *h->songs[i].path;
    free(heard);
    return count;
}
