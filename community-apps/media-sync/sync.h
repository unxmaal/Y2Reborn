/* What has to be on the player of one server, and making it so. It knows nothing of the pages, and of the server only service.h.
 * It sees and removes files in this server's folder alone. SPDX-License-Identifier: MIT */
#ifndef SYNC_H
#define SYNC_H
#include "service.h"

typedef struct {
    char *path;                      /* sd/Server/Artist/Album/01 Song.flac */
    char *id;                        /* the server's; NULL for a playlist, whose text is in `text` */
    char *text;
    int mp3;                         /* 0: the original; or the kbit/s to convert to */
    char *title;
    int64_t size;                    /* 0: not known */
    int64_t ms;                      /* how long it plays; 0: not known */
    char key[33];                    /* another key: it changed on the server */
    bool song, there;                /* there: on the player, and not changed on the server */
    int64_t held;                    /* the size of what is on the player */
    enum { UNKNOWN, SAME, OTHER } loaded;
} wanted;

typedef struct {
    y2_program *p;
    const service *kind;
    const account *from;
    const char *storage;             /* "internal" or "sd" */
    const char *folder;              /* this server's */
    const char *index;               /* the app's file that says what was loaded */
    int quality;                     /* 0: as it is; or the kbit/s of an MP3 */
    wanted **all;
    int count, room;
    void *by_path, *by_id;           /* the same to search in, <search.h> */
    y2_music_file *held[2], **old;   /* what is on the storages, and what of it nobody wants */
    int old_count, songs, missing;
    int files;                       /* of all servers on this storage, when this sync is done */
    int64_t old_size, missing_size;
    /* While it loads: false to stop. `done` songs of `missing`. */
    bool (*show)(void *with, const char *title, int done, int missing, int part);
    void *with;
} sync_job;

/* Everything of a playlist, artist or album; `playlist` names what it becomes on the player, NULL for none. NULL, or what to
 * tell the owner: sync nothing then. What the server has no more is no error: it is just not wanted. */
const char *sync_want(sync_job *, group, const char *id, const char *playlist);
/* Compare with what is there. NULL, or what to tell the owner; nothing was changed then. */
const char *sync_compare(sync_job *);
/* Remove what nobody wants. How many were songs, or -1 with errno set. */
int sync_remove_old(sync_job *);
/* Load what is missing. NULL when all was tried, or why it stopped; `*loaded` and `*failed` count songs. */
const char *sync_load(sync_job *, int *loaded, int *failed);
void sync_free(sync_job *);
#endif
