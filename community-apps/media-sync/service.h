/* What the app needs from a server, in plain words: no address, no JSON and no name of a service beyond this line.
 * A new service is one file in services/ that fills in a `service`, and one line in services.c. The pages show what it can do.
 * SPDX-License-Identifier: MIT */
#ifndef SERVICE_H
#define SERVICE_H
#include "y2program.h"

/* How to reach the owner's server. Saved as it is, so it never holds the password. */
typedef struct {
    char url[300];                   /* https://music.example.org, no / at the end */
    char user[100];                  /* to show; may be "" */
    char login[400];                 /* what proves who asks, in the service's own form */
    char member[80];                 /* the server's id of the user, for a service that needs it */
    char device[40];                 /* made once for each server added: who this player is */
} account;

typedef struct { char name[100], url[300], other_url[300]; } nearby;    /* `other_url`: to try when `url` doesn't answer */

typedef enum { PLAYLISTS, ARTISTS, ALBUMS, MOVIES, SHOWS } group;
#define GROUPS 5
#define FAVORITES "*favorites*"      /* among the playlists of every service: all the user has marked */
typedef struct {
    char id[128], name[200];
    char about[120];                 /* "12 songs", an album's artist, "2019 · 1 h 42 min", or "" */
    char more[60];                   /* of a show: "18 episodes, 13 unwatched", or "" */
    char cover[128];                 /* what `cover` takes, or "" */
    int64_t ms;                      /* of a movie: how long it plays; 0: not known */
    int next;                        /* of a chosen show: only so many unwatched episodes; 0: all */
} entry;

/* A song as the server tells of it. The texts are good until `take` returns. Unknown: "" or 0. */
typedef struct {
    const char *id, *title, *artist, *album;
    const char *kind;                /* "flac", "mp3", ... */
    const char *cover;               /* what `cover` takes */
    int track, disc;
    int64_t size;                    /* of the original file */
    int64_t ms;                      /* how long it plays */
    bool in_playlist;                /* false: it only comes along, such as the songs of a favorite album */
} song;
typedef void (*take_song)(void *with, const song *);

/* A movie or an episode as the server tells of it; the same rules. What the player can show is decided in sync.c, not here. */
typedef struct {
    const char *id, *title;
    const char *show;                /* "" for a movie */
    int year, season, episode;
    const char *kind;                /* of the file: "mp4", "mkv", ... */
    const char *picture, *sound;     /* how they are coded: "h264", "aac", ... */
    bool simple;                     /* the picture has 8 bits and is not interlaced */
    int width, height, kbits;        /* all of the file, a second */
    int64_t size, ms;
    int sound_track;                 /* the one this user hears; -1: not known */
    bool other_sound;                /* it isn't the one the file begins with */
    int subtitles;                   /* those this user sees, when they are text; -1: none */
    const char *cover;
    bool seen;                       /* this user watched it */
} video;
typedef void (*take_video)(void *with, const video *);

typedef enum { WAITING, APPROVED, REFUSED } approval;

/* Each `const char *` answer is NULL when it worked, or what to tell the owner. What a service can't do is NULL. */
typedef struct {
    const char *id, *name;           /* `id` is saved: keep it for good */
    const char *about;               /* under the name when a server is added */
    const char *example;             /* an address as an owner would write it */
    int port;                        /* the usual one, to try when none was written */

    /* Ask the home network who is there: how many were found. */
    int (*search)(y2_program *, nearby *found, int room);
    /* Is there such a server at `a->url`? Its name into `name`. */
    bool (*reach)(y2_program *, account *a, char name[100]);

    /* Show `code`, and ask `approved` every few seconds. `code_on` says where the owner writes it. */
    const char *(*ask_code)(y2_program *, account *, char code[16], char secret[200]);
    approval (*approved)(y2_program *, account *, const char *secret);
    const char *code_steps[3];
    /* `user` may be empty when `key_name` is there: then `secret` is a key. */
    const char *(*sign_in)(y2_program *, account *, const char *user, const char *secret);
    const char *key_name;
    void (*sign_out)(y2_program *, const account *);

    /* A header for each request and load, or "". */
    void (*header)(const account *, char *text, size_t size);
    bool (*answers)(y2_program *, const account *);     /* the server is still there */

    /* What there is to choose, from number `start`, to free(). `*more`: there are others after these. */
    const char *(*list)(y2_program *, const account *, group, const char *search, int start, entry **, int *count, bool *more);
    /* Hand over each song of one. After an answer other than NULL they were not all; GONE: the server has it no more. */
    const char *(*songs)(y2_program *, const account *, group, const char *id, take_song, void *with);

    /* Addresses to load from, to free(). `mp3` is 0 for the original, or the kbit/s to convert to. `other_way`: the first
     * address was refused; NULL when there is no other. */
    char *(*song)(const account *, const char *id, int mp3, bool other_way);
    char *(*cover)(const account *, const char *id, int side);          /* about `side` pixels wide */

    /* For a service with movies and shows; else all three are NULL. `videos` hands over one movie, or every episode of a show
     * in their order. */
    const char *(*videos)(y2_program *, const account *, group, const char *id, take_video, void *with);
    /* `kbits` is 0 for the original, or what picture and sound together may take a second: an MP4 with H.264 and AAC, not
     * larger than the screen. */
    char *(*video)(const account *, const char *id, int sound_track, int kbits, bool other_way);
    char *(*subtitles)(const account *, const char *id, int which);     /* as an .srt */
} service;

extern const char GONE[], NO_ANSWER[], NO_MEMORY[], SIGN_IN_AGAIN[];
extern const service *const services[];                 /* the last one is NULL */
const service *service_named(const char *id);
bool has_group(const service *, group);

/* For the services' files. */
typedef struct { entry *all; int count, room; } entries;
bool entries_add(entries *, const entry *);           /* false: no memory */
/* `text` holds `part`, whatever its capital letters. */
bool has_text(const char *text, const char *part);
/* An `entry` of what the server says; `about` and `cover` may be "". */
entry an_entry(const char *id, const char *name, const char *about, const char *cover);
/* "12 songs", or "" when the server doesn't say. */
void count_text(char *text, size_t size, int64_t count, const char *what);
#endif
