/* What has to be on the player of one server, and making it so. It knows nothing of the pages, and of the server only service.h.
 * It sees and removes files in this server's folder alone. SPDX-License-Identifier: MIT */
#ifndef SYNC_H
#define SYNC_H
#include "service.h"

typedef enum { A_PLAYLIST, A_COVER, A_SONG, A_VIDEO, SUBTITLES } what;
typedef struct {
    what is;
    bool video;                      /* in the folder for videos, not that for music */
    char *path;                      /* sd/Server/Artist/Album/01 Song.flac */
    char *id;                        /* the server's; NULL for a playlist, whose text is in `text` */
    char *text;
    int kbits;                       /* 0: the original; or what the server converts to */
    int track;                       /* which sound, or which subtitles */
    char *title, *artist, *cover;    /* to show; `cover` as the service takes it, or "" */
    int64_t size;                    /* 0: not known */
    int64_t ms;                      /* how long it plays; 0: not known */
    char key[33];                    /* another key: it changed on the server */
    bool there;                      /* on the player, and not changed on the server */
    int64_t held;                    /* the size of what is on the player */
    enum { UNKNOWN, SAME, OTHER } loaded;
} wanted;
typedef struct { y2_music_file *file; bool video; } old_file;
typedef struct { int kbits, original_kbits; } video_quality;     /* an original with no more than this stays as it is */

typedef struct {
    y2_program *p;
    const service *kind;
    const account *from;
    const char *storage;             /* "internal" or "sd" */
    const char *folder;              /* this server's */
    const char *index;               /* the app's file that says what was loaded */
    int quality;                     /* of songs: 0 as they are; or the kbit/s of an MP3 */
    video_quality videos;
    wanted **all;
    int count, room;
    void *by_path, *by_id;           /* the same to search in, <search.h> */
    y2_music_file *held[4];          /* what is on the storages */
    old_file *old;                   /* what of it nobody wants */
    int old_count, old_songs, old_videos;
    bool watched;                    /* some of that may be what was watched */
    int missing;                     /* songs and videos */
    int files;                       /* of all servers on this storage, when this sync is done */
    int64_t old_size, missing_size;  /* about, for what is converted */
    /* While it loads: false to stop. `done` of `missing`; `part` of 1000 of all there is to load. */
    bool (*show)(void *with, const wanted *, int done, int missing, int part);
    void *with;
    char failed[200];                /* the first that didn't come, and why */
    const char *why_failed;
} sync_job;

/* Everything of one that was chosen; `playlist` names what it becomes on the player, NULL for none. NULL, or what to tell the
 * owner: sync nothing then. What the server has no more is no error: it is just not wanted. */
const char *sync_want(sync_job *, group, const entry *, const char *playlist);
/* Compare with what is there. NULL, or what to tell the owner; nothing was changed then. */
const char *sync_compare(sync_job *);
/* Remove what nobody wants. 0, or -1 with errno set. */
int sync_remove_old(sync_job *);
/* Load what is missing. NULL when all was tried, or why it stopped; */
typedef struct { int songs, videos, failed; } came;
const char *sync_load(sync_job *, came *);
/* How many of a kind are there now. */
int sync_there(const sync_job *, what);
/* What this server's files take now, after sync_compare(); -1: not known. */
int64_t sync_size(sync_job *);
void sync_free(sync_job *);
#endif
