/* What can be counted in the plays. SPDX-License-Identifier: MIT */
#ifndef PLAYS_H
#define PLAYS_H
#include "history.h"

typedef struct { const play *all; int count; } span;              /* a part of the history */

/* Days since 1970; `at` is that of a play. */
int day_of(int64_t at);
int weekday_of(int day);                                          /* 0: Monday */
int hour_of(int64_t at);
int month_of(int day);                                            /* months since the year 0 */
span history_days(const history *, int first, int last);

typedef struct { const char *name; int days; } period;            /* 0 days: everything */
enum { PERIODS = 4 };
extern const period periods[PERIODS];

typedef enum { BY_SONG, BY_ARTIST, BY_ALBUM, BY_GENRE } rank_by;
/* Only what belongs to one artist, album or genre. */
typedef struct { rank_by by; const char *name, *artist; } part;
typedef struct {
    const char *name, *artist;                                    /* `artist` of a song or an album, or "" */
    const play *first, *last;
    int plays;
    int64_t seconds;
} ranked;
/* The plays added up by song, artist, album or genre, most played first; `only` NULL: all of them. How many; `out` is to free(). */
int rank_plays(span, rank_by, const part *only, ranked **out);

int64_t seconds_of(span);
/* The longest run of days with music, and the one that still goes on. */
void streaks_of(span, int today, int *longest, int *now);
/* How many of the songs on the player were played. */
int songs_heard(const history *);
#endif
