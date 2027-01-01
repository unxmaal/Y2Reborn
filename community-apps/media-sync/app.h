/* What the pages share. SPDX-License-Identifier: MIT */
#ifndef APP_H
#define APP_H
#include "service.h"
#include "y2ui.h"

#define SERVERS 12

typedef struct {
    int number;                      /* for good; its files are named after it */
    char type[24];
    const service *kind;             /* NULL: this version doesn't know it */
    char name[108];                  /* as the owner sees it */
    char folder[108];                /* in App Music/media-sync, for good */
    account at;
    char *chosen;                    /* lines of group, id and name: "1\t8f3a\tBjörk\n" */
    int songs;                       /* after the last sync; -1: never synced */
} server;

typedef struct {
    y2_program *p;
    server *all[SERVERS];
    int count;
    char storage[12];                /* "sd", "internal" or "" */
    int quality;                     /* in `qualities` */
    bool end;                        /* the app was told to end */
} app;

/* main.c: a page's answer; true when it was given. */
bool answered(app *, int answer);
bool say(app *, const char *title, const char *text);

/* servers.c: what is kept. Every change is saved at once. */
bool load_all(app *);
void save_settings(const app *);
void save_servers(const app *);
void save_chosen(const app *, const server *);
server *add_server(app *, const service *, const account *, const char *name);      /* NULL: no room */
void drop_server(app *, server *);
char *file_of(const server *, const char *what, char name[40]);

/* connect.c */
void add_page(app *);
bool sign_in_page(app *, const service *, account *);        /* `url` is known to answer */

/* choose.c */
bool is_chosen(const server *, group, const char *id);
int chosen_count(const server *, group);
bool next_chosen(const char **at, group *, entry *);         /* walks `chosen` */
void choose_page(app *, server *, group);
#endif
