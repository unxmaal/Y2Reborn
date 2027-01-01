/* Jellyfin, 10.9 and later: https://api.jellyfin.org. The only file that knows it. SPDX-License-Identifier: MIT */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "../service.h"
#include "y2json.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define PAGE 200
#define PORT 8096
#define SEARCH_PORT 7359
#define SEARCH_MS 2000

/* ---- Asking ---- */

static void header(const account *a, char *text, size_t size) {
    snprintf(text, size, "Authorization: MediaBrowser Client=\"Media Sync\", Device=\"Y2\", DeviceId=\"%s\", Version=\"1\"%s%s%s", a->device,
             *a->login ? ", Token=\"" : "", a->login, *a->login ? "\"" : "");
}
/* The status, or -1. `data` NULL: GET, else POST. */
static int ask(y2_program *p, const account *a, const char *path, const char *data, y2_json **answer) {
    char *address = NULL, *body = NULL, who[700];
    header(a, who, sizeof(who));
    const char *const headers[] = {who, "Content-Type: application/json", "Accept: application/json", NULL};
    *answer = NULL;
    if (asprintf(&address, "%s%s", a->url, path) < 0) return -1;
    int status = y2_request(p, address, &(y2_ask){.headers = headers, .data = data, .size = data ? strlen(data) : 0}, &body, NULL);
    if (status >= 200 && status < 300) *answer = y2_json_read(body);
    free(address); free(body);
    return status;
}
static const char *words_for(int status) {
    static char said[80];
    if (status < 0 || status >= 502) return NO_ANSWER;
    if (status == 401) return SIGN_IN_AGAIN;
    if (status == 404) return GONE;
    snprintf(said, sizeof(said), "The server can't do that now (%d).", status);
    return said;
}
static bool answers(y2_program *p, const account *a) {
    y2_json *answer;
    int status = ask(p, a, "/System/Info/Public", NULL, &answer);
    y2_json_free(answer);
    return status == 200;
}

/* ---- Finding it ---- */

typedef struct { nearby *found; int count, room; } finding;
/* One answer: {"Address":"http://…","Id":"…","Name":"…"}. The address may be one for outside, so the sender's is kept too. */
static bool note_found(void *with, const char *from, const char *text) {
    finding *all = with;
    y2_json *answer = y2_json_read(text);
    const char *url = y2_json_text(answer, "Address"), *name = y2_json_text(answer, "Name");
    nearby one = {0};
    bool new = !strncmp(url, "http", 4) && strlen(url) < sizeof(one.url);
    snprintf(one.name, sizeof(one.name), "%s", *name ? name : "Jellyfin");
    snprintf(one.url, sizeof(one.url), "%s", url);
    snprintf(one.other_url, sizeof(one.other_url), "http://%s:%d", from, PORT);
    for (size_t end = strlen(one.url); end && one.url[end - 1] == '/';) one.url[--end] = 0;
    for (int i = 0; i < all->count; i++) new = new && strcmp(all->found[i].url, one.url);
    if (new) all->found[all->count++] = one;
    y2_json_free(answer);
    return all->count < all->room;
}
static int search(y2_program *p, nearby *found, int room) {
    finding all = {.found = found, .room = room};
    y2_ask_nearby(p, SEARCH_PORT, "who is JellyfinServer?", SEARCH_MS, note_found, &all);
    return all.count;
}
static bool reach(y2_program *p, account *a, char name[100]) {
    y2_json *answer;
    ask(p, a, "/System/Info/Public", NULL, &answer);
    bool there = strcasestr(y2_json_text(answer, "ProductName"), "jellyfin");
    const char *said = y2_json_text(answer, "ServerName");
    snprintf(name, 100, "%s", *said ? said : "Jellyfin");
    y2_json_free(answer);
    return there;
}

/* ---- Signing in ---- */

/* "text" as JSON writes it, into `to`. */
static void quote(FILE *to, const char *text) {
    fputc('"', to);
    for (; *text; text++) {
        if (*text == '"' || *text == '\\') fputc('\\', to);
        if ((unsigned char)*text >= 32) fputc(*text, to);
    }
    fputc('"', to);
}
/* {"`one`":"…","`two`":"…"}, to free(); `two` may be NULL. */
static char *asked_with(const char *one, const char *first, const char *two, const char *second) {
    char *text = NULL;
    size_t size;
    FILE *to = open_memstream(&text, &size);
    if (!to) return NULL;
    fprintf(to, "{\"%s\":", one); quote(to, first);
    if (two) { fprintf(to, ",\"%s\":", two); quote(to, second); }
    fputc('}', to);
    return fclose(to) ? NULL : text;
}
static const char *signed_in(account *a, int status, const y2_json *answer) {
    const char *token = y2_json_text(answer, "AccessToken"), *member = y2_json_text(answer, "User.Id");
    if (status != 200) return words_for(status);
    if (!*token || strlen(token) >= sizeof(a->login) || !*member || strlen(member) >= sizeof(a->member)) return "This server's answer makes no sense.";
    snprintf(a->login, sizeof(a->login), "%s", token);
    snprintf(a->member, sizeof(a->member), "%s", member);
    snprintf(a->user, sizeof(a->user), "%s", y2_json_text(answer, "User.Name"));
    return NULL;
}
static const char *sign_in(y2_program *p, account *a, const char *user, const char *secret) {
    y2_json *answer;
    char *data = asked_with("Username", user, "Pw", secret);
    *a->login = 0;
    if (!data) return NO_MEMORY;
    int status = ask(p, a, "/Users/AuthenticateByName", data, &answer);
    explicit_bzero(data, strlen(data));
    free(data);
    const char *problem = status == 401 ? "Wrong username or password." : signed_in(a, status, answer);
    y2_json_free(answer);
    return problem;
}
static const char *ask_code(y2_program *p, account *a, char code[16], char secret[200]) {
    y2_json *answer;
    *a->login = 0;
    int status = ask(p, a, "/QuickConnect/Initiate", "", &answer);
    snprintf(code, 16, "%s", y2_json_text(answer, "Code"));
    snprintf(secret, 200, "%s", y2_json_text(answer, "Secret"));
    y2_json_free(answer);
    if (status == 401) return "Quick Connect is switched off on this server.";
    return status == 200 && *code && *secret ? NULL : words_for(status);
}
static approval approved(y2_program *p, account *a, const char *secret) {
    y2_json *answer;
    char *coded = y2_url_text(secret), *path = NULL, *data;
    if (!coded || asprintf(&path, "/QuickConnect/Connect?secret=%s", coded) < 0) path = NULL;
    free(coded);
    int status = path ? ask(p, a, path, NULL, &answer) : -1;
    free(path);
    if (status < 0) return WAITING;              /* Wi-Fi may come back */
    bool yes = y2_json_number(answer, "Authenticated") == 1;
    y2_json_free(answer);
    if (!yes) return status == 200 ? WAITING : REFUSED;
    data = asked_with("Secret", secret, NULL, NULL);
    status = data ? ask(p, a, "/Users/AuthenticateWithQuickConnect", data, &answer) : -1;
    const char *problem = signed_in(a, status, data ? answer : NULL);
    if (data) y2_json_free(answer);
    free(data);
    return problem ? REFUSED : APPROVED;
}
static void sign_out(y2_program *p, const account *a) {
    y2_json *answer;
    ask(p, a, "/Sessions/Logout", "", &answer);
    y2_json_free(answer);
}

/* ---- What there is ---- */

/* A page of items. `which` is the part of the address after the user. */
static const char *page(y2_program *p, const account *a, const char *path, const char *which, int start, y2_json **answer) {
    char *address = NULL;
    *answer = NULL;
    if (asprintf(&address, "%s?userId=%s&startIndex=%d&limit=%d%s", path, a->member, start, PAGE, which) < 0) return NO_MEMORY;
    int status = ask(p, a, address, NULL, answer);
    free(address);
    if (status != 200) return words_for(status);
    /* An answer that is none must never look like an empty list. */
    return y2_json_at(*answer, "Items") ? NULL : "This server's answer makes no sense.";
}
static const char *list(y2_program *p, const account *a, group g, const char *search, int start, entry **found, int *count, bool *more) {
    static const char *const kinds[GROUPS] = {"&includeItemTypes=Playlist&mediaTypes=Audio&recursive=true&sortBy=SortName", "&sortBy=SortName",
                                              "&includeItemTypes=MusicAlbum&recursive=true&sortBy=SortName"};
    char which[900], *word = y2_url_text(search);
    entries to = {0};
    y2_json *answer;
    *found = NULL; *count = 0; *more = false;
    if (!word) return NO_MEMORY;
    snprintf(which, sizeof(which), "%s&enableImages=false%s%s", kinds[g], *word ? "&searchTerm=" : "", word);
    free(word);
    const char *problem = page(p, a, g == ARTISTS ? "/Artists/AlbumArtists" : "/Items", which, start, &answer);
    int seen = 0;
    for (const y2_json *one = y2_json_first(y2_json_at(answer, "Items")); one && !problem; one = y2_json_next(one), seen++)
        if (!entries_add(&to, y2_json_text(one, "Id"), y2_json_text(one, "Name"))) problem = NO_MEMORY;
    *more = seen && start + seen < y2_json_number(answer, "TotalRecordCount");
    y2_json_free(answer);
    if (problem) { free(to.all); return problem; }
    *found = to.all; *count = to.count;
    return NULL;
}

/* ---- The songs ---- */

/* "mov,mp4,m4a,3gp" is what an .m4a is for the server. */
static const char *kind_of(const y2_json *source, char kind[12]) {
    const char *said = y2_json_text(source, "Container");
    size_t length = strcspn(said, ",");
    if (strstr(said, "mp4") || strstr(said, "m4a")) return "m4a";
    snprintf(kind, 12, "%.*s", (int)(length < 11 ? length : 11), said);
    return kind;
}
static void hand_over(const y2_json *one, bool in_playlist, take_song take, void *with) {
    char kind[12];
    const y2_json *source = y2_json_first(y2_json_at(one, "MediaSources"));
    const char *artist = y2_json_text(one, "AlbumArtist"), *cover = y2_json_text(one, "AlbumPrimaryImageTag");
    if (strcmp(y2_json_text(one, "Type"), "Audio")) return;
    if (!*artist) artist = y2_json_text(y2_json_first(y2_json_at(one, "Artists")), NULL);
    take(with, &(song){
        .id = y2_json_text(one, "Id"), .title = y2_json_text(one, "Name"), .artist = artist, .album = y2_json_text(one, "Album"),
        .kind = kind_of(source, kind), .cover = *cover ? y2_json_text(one, "AlbumId") : "",
        .track = (int)y2_json_number(one, "IndexNumber"), .disc = (int)y2_json_number(one, "ParentIndexNumber"),
        .size = y2_json_number(source, "Size"), .ms = y2_json_number(one, "RunTimeTicks") / 10000, .in_playlist = in_playlist});
}
/* All pages of `which`: songs, or with `albums` the songs of each album. */
static const char *all_songs(y2_program *p, const account *a, const char *path, const char *which, bool in_playlist, take_song take, void *with) {
    for (int64_t start = 0, all = 1; start < all;) {
        y2_json *answer;
        int64_t seen = 0;
        const char *problem = page(p, a, path, which, (int)start, &answer);
        for (const y2_json *one = y2_json_first(y2_json_at(answer, "Items")); one; one = y2_json_next(one), seen++)
            hand_over(one, in_playlist, take, with);
        all = y2_json_number(answer, "TotalRecordCount");
        y2_json_free(answer);
        if (problem) return problem;
        start += seen;
        if (!seen && start < all) return "The server's list ended early. Try again.";
    }
    return NULL;
}
#define SONGS "&includeItemTypes=Audio&recursive=true&fields=MediaSources&sortBy=ParentIndexNumber,IndexNumber,SortName"
static const char *album(y2_program *p, const account *a, const char *id, take_song take, void *with) {
    char which[400];
    snprintf(which, sizeof(which), SONGS "&parentId=%s", id);
    return all_songs(p, a, "/Items", which, false, take, with);
}
static const char *favorites(y2_program *p, const account *a, take_song take, void *with) {
    const char *problem = all_songs(p, a, "/Items", SONGS "&isFavorite=true", true, take, with);
    for (int start = 0, more = 1; more && !problem;) {
        y2_json *albums;
        int seen = 0;
        problem = page(p, a, "/Items", "&includeItemTypes=MusicAlbum&recursive=true&isFavorite=true&sortBy=SortName", start, &albums);
        for (const y2_json *one = y2_json_first(y2_json_at(albums, "Items")); one && !problem; one = y2_json_next(one), seen++)
            problem = album(p, a, y2_json_text(one, "Id"), take, with);
        start += seen;
        more = seen && start < y2_json_number(albums, "TotalRecordCount");
        y2_json_free(albums);
    }
    return problem;
}
/* Is it still there? A list of what is gone could look like an empty one. */
static const char *still_there(y2_program *p, const account *a, const char *id) {
    char path[300];
    y2_json *answer;
    snprintf(path, sizeof(path), "/Items/%s?userId=%s", id, a->member);
    int status = ask(p, a, path, NULL, &answer);
    y2_json_free(answer);
    return status == 200 ? NULL : words_for(status);
}
static const char *songs(y2_program *p, const account *a, group g, const char *id, take_song take, void *with) {
    char text[400], *coded;
    if (g == PLAYLISTS && !strcmp(id, FAVORITES)) return favorites(p, a, take, with);
    if (!(coded = y2_url_text(id))) return NO_MEMORY;
    const char *problem = still_there(p, a, coded);
    if (!problem && g == ALBUMS) problem = album(p, a, coded, take, with);
    else if (!problem && g == ARTISTS) {
        snprintf(text, sizeof(text), SONGS "&albumArtistIds=%s", coded);
        problem = all_songs(p, a, "/Items", text, false, take, with);
    } else if (!problem) {
        snprintf(text, sizeof(text), "/Playlists/%s/Items", coded);
        problem = all_songs(p, a, text, "&fields=MediaSources", true, take, with);
    }
    free(coded);
    return problem;
}

/* ---- Files ---- */

static char *address_of(const account *a, const char *before, const char *id, const char *after) {
    char *address = NULL, *coded = y2_url_text(id);
    if (!coded || asprintf(&address, "%s%s%s%s", a->url, before, coded, after) < 0) address = NULL;
    free(coded);
    return address;
}
static char *song_address(const account *a, const char *id, int mp3, bool other_way) {
    char after[100];
    snprintf(after, sizeof(after), "/stream.mp3?audioCodec=mp3&audioBitRate=%d", mp3 * 1000);
    if (mp3) return other_way ? NULL : address_of(a, "/Audio/", id, after);
    /* A user who may listen but not download gets the same file as a stream. */
    return other_way ? address_of(a, "/Audio/", id, "/stream?static=true") : address_of(a, "/Items/", id, "/Download");
}
static char *cover_address(const account *a, const char *id) {
    return address_of(a, "/Items/", id, "/Images/Primary?maxWidth=600&maxHeight=600&format=Jpg");
}

const service jellyfin = {
    .id = "jellyfin", .name = "Jellyfin", .about = "Code on your phone", .example = "192.168.1.20", .port = PORT,
    .search = search, .reach = reach, .ask_code = ask_code, .approved = approved,
    .code_on = "In Jellyfin on your phone or computer, open your profile, choose Quick Connect and enter this code.",
    .sign_in = sign_in, .sign_out = sign_out, .header = header, .answers = answers,
    .list = list, .songs = songs, .song = song_address, .cover = cover_address,
};
