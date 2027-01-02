/* Servers that speak the Subsonic or OpenSubsonic API: Navidrome, Gonic, Airsonic, Ampache, Nextcloud Music and others.
 * https://opensubsonic.netlify.app. The only file that knows it. SPDX-License-Identifier: MIT */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "../md5.h"
#include "../service.h"
#include "y2json.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/random.h>

#define ALWAYS "v=1.16.1&c=y2-media-sync&f=json"
#define PAGE 200

/* ---- Asking ---- */

static char *address_of(const account *a, const char *what, const char *id, const char *more) {
    char *address = NULL, *coded = y2_url_text(id);
    if (coded && asprintf(&address, "%s/rest/%s.view?%s&" ALWAYS "%s%s%s", a->url, what, a->login, *id ? "&id=" : "", coded, more) < 0)
        address = NULL;
    free(coded);
    return address;
}
static const char *words_for(const y2_json *answer) {
    static char said[200];
    int code = (int)y2_json_number(answer, "error.code");
    const char *words = y2_json_text(answer, "error.message");
    switch (code) {
    case 40: case 44: return "Wrong username, password or key.";
    case 41: case 42: return "This server wants an API key. Leave the username empty and enter the key as the password.";
    case 70: return GONE;
    default: snprintf(said, sizeof(said), "The server says: %s", *words ? words : "it can't do that."); return said;
    }
}
/* Ask for `what` ("getPlaylist"). The answer inside "subsonic-response", part of `*held`, which y2_json_free() ends; or NULL,
 * and `*problem` says why. */
static const y2_json *ask(y2_program *p, const account *a, const char *what, const char *id, const char *more, y2_json **held, const char **problem) {
    char *address = address_of(a, what, id, more), *body = NULL;
    *held = NULL;
    *problem = NO_ANSWER;
    int status = address ? y2_fetch(p, address, &body, NULL) : -1;
    free(address);
    if (status < 0) return NULL;
    *held = y2_json_read(body);
    free(body);
    const y2_json *answer = y2_json_at(*held, "subsonic-response");
    bool good = !strcmp(y2_json_text(answer, "status"), "ok");
    if (answer) *problem = good ? NULL : words_for(answer);
    return good ? answer : NULL;
}
static bool answers(y2_program *p, const account *a) {
    y2_json *held;
    const char *problem;
    bool there = ask(p, a, "ping", "", "", &held, &problem) != NULL;
    y2_json_free(held);
    return there;
}

/* ---- Signing in ---- */

/* A server that refuses is there too. */
static bool reach(y2_program *p, account *a, char name[100]) {
    y2_json *held;
    const char *problem;
    ask(p, a, "ping", "", "", &held, &problem);
    const y2_json *answer = y2_json_at(held, "subsonic-response");
    const char *type = y2_json_text(answer, "type");
    snprintf(name, 100, "%s", *type ? type : "Music server");
    if (*name >= 'a' && *name <= 'z') *name = (char)(*name - 'a' + 'A');
    y2_json_free(held);
    return answer;
}
/* The password goes nowhere, not into a file either: the server compares this. */
static const char *sign_in(y2_program *p, account *a, const char *user, const char *secret) {
    uint8_t random[8];
    char salt[17], token[33], *name = y2_url_text(*user ? user : secret);
    y2_json *held;
    const char *problem;
    if (!name || getrandom(random, sizeof(random), 0) != (ssize_t)sizeof(random)) { free(name); return NO_MEMORY; }
    for (int i = 0; i < 8; i++) snprintf(salt + 2 * i, 3, "%02x", random[i]);
    md5(token, (const char *const[]){secret, salt, NULL});
    snprintf(a->user, sizeof(a->user), "%s", user);
    int size = *user ? snprintf(a->login, sizeof(a->login), "u=%s&t=%s&s=%s", name, token, salt)
                     : snprintf(a->login, sizeof(a->login), "apiKey=%s", name);
    free(name);
    if ((size_t)size >= sizeof(a->login)) return "This username or key is too long.";
    ask(p, a, "ping", "", "", &held, &problem);
    y2_json_free(held);
    return problem;
}

/* ---- What there is ---- */

/* `counted` names the number of what is in one, "songs" of a playlist; NULL: its artist stands under it. */
static const char *all_of(const y2_json *one, const char *search, const char *counted, const char *what, entries *to) {
    for (; one; one = y2_json_next(one)) {
        char count[40] = "";
        if (counted) count_text(count, sizeof(count), y2_json_number(one, counted), what);
        entry found = an_entry(y2_json_text(one, "id"), y2_json_text(one, "name"), counted ? count : y2_json_text(one, "artist"), y2_json_text(one, "coverArt"));
        if (has_text(found.name, search) && !entries_add(to, &found)) return NO_MEMORY;
    }
    return NULL;
}
static const char *list_playlists(y2_program *p, const account *a, const char *search, entries *to) {
    y2_json *held;
    const char *problem;
    const y2_json *answer = ask(p, a, "getPlaylists", "", "", &held, &problem);
    if (answer) problem = all_of(y2_json_first(y2_json_at(answer, "playlists.playlist")), search, "songCount", "song", to);
    y2_json_free(held);
    return problem;
}
/* The server sends all artists at once, under their first letters. */
static const char *list_artists(y2_program *p, const account *a, const char *search, entries *to) {
    y2_json *held;
    const char *problem;
    const y2_json *answer = ask(p, a, "getArtists", "", "", &held, &problem);
    for (const y2_json *letter = y2_json_first(y2_json_at(answer, "artists.index")); letter && !problem; letter = y2_json_next(letter))
        problem = all_of(y2_json_first(y2_json_at(letter, "artist")), search, "albumCount", "album", to);
    y2_json_free(held);
    return problem;
}
static const char *list_albums(y2_program *p, const account *a, const char *search, int start, entries *to, bool *more) {
    char which[700], *word = y2_url_text(search);
    y2_json *held;
    const char *problem;
    if (!word) return NO_MEMORY;
    if (*search) snprintf(which, sizeof(which), "&query=%s&albumCount=%d&albumOffset=%d&artistCount=0&songCount=0", word, PAGE, start);
    else snprintf(which, sizeof(which), "&type=alphabeticalByName&size=%d&offset=%d", PAGE, start);
    free(word);
    const y2_json *answer = ask(p, a, *search ? "search3" : "getAlbumList2", "", which, &held, &problem);
    const y2_json *first = y2_json_first(y2_json_at(answer, *search ? "searchResult3.album" : "albumList2.album"));
    if (answer) problem = all_of(first, "", NULL, NULL, to);
    *more = to->count >= PAGE;
    y2_json_free(held);
    return problem;
}
static const char *list(y2_program *p, const account *a, group g, const char *search, int start, entry **found, int *count, bool *more) {
    entries to = {0};
    *more = false;
    const char *problem = g == PLAYLISTS ? list_playlists(p, a, search, &to) : g == ARTISTS ? list_artists(p, a, search, &to)
                        : list_albums(p, a, search, start, &to, more);
    if (problem) { free(to.all); to = (entries){0}; }
    *found = to.all; *count = to.count;
    return problem;
}

/* ---- The songs ---- */

static const char *first_text(const y2_json *from, const char *name, const char *other) {
    const char *text = y2_json_text(from, name);
    return *text ? text : y2_json_text(from, other);
}
static void hand_over(const y2_json *one, bool in_playlist, take_song take, void *with) {
    for (; one; one = y2_json_next(one)) {
        if (y2_json_number(one, "isDir") || !strcmp(y2_json_text(one, "type"), "video")) continue;
        take(with, &(song){
            .id = y2_json_text(one, "id"), .title = first_text(one, "title", "name"),
            .artist = first_text(one, "displayAlbumArtist", "artist"), .album = y2_json_text(one, "album"),
            .kind = y2_json_text(one, "suffix"), .cover = y2_json_text(one, "coverArt"),
            .track = (int)y2_json_number(one, "track"), .disc = (int)y2_json_number(one, "discNumber"),
            .size = y2_json_number(one, "size"), .ms = y2_json_number(one, "duration") * 1000, .in_playlist = in_playlist});
    }
}
static const char *album(y2_program *p, const account *a, const char *id, take_song take, void *with) {
    y2_json *held;
    const char *problem;
    hand_over(y2_json_first(y2_json_at(ask(p, a, "getAlbum", id, "", &held, &problem), "album.song")), false, take, with);
    y2_json_free(held);
    return problem;
}
static const char *each_album(y2_program *p, const account *a, const y2_json *one, take_song take, void *with) {
    const char *problem = NULL;
    for (; one && !problem; one = y2_json_next(one)) problem = album(p, a, y2_json_text(one, "id"), take, with);
    return problem;
}
static const char *songs(y2_program *p, const account *a, group g, const char *id, take_song take, void *with) {
    y2_json *held;
    const char *problem;
    if (g == ALBUMS) return album(p, a, id, take, with);
    bool favorites = g == PLAYLISTS && !strcmp(id, FAVORITES);
    const y2_json *answer = ask(p, a, g == ARTISTS ? "getArtist" : favorites ? "getStarred2" : "getPlaylist", favorites ? "" : id, "", &held, &problem);
    if (g == PLAYLISTS) hand_over(y2_json_first(y2_json_at(answer, favorites ? "starred2.song" : "playlist.entry")), true, take, with);
    if (answer) problem = each_album(p, a, y2_json_first(y2_json_at(answer, g == ARTISTS ? "artist.album" : "starred2.album")), take, with);
    y2_json_free(held);
    return problem;
}

/* ---- Files ---- */

static char *song_address(const account *a, const char *id, int mp3, bool other_way) {
    char more[48] = "";
    if (mp3 && other_way) return NULL;
    if (mp3) snprintf(more, sizeof(more), "&format=mp3&maxBitRate=%d", mp3);
    /* A user who may listen but not download gets the same file as a stream. */
    else if (other_way) snprintf(more, sizeof(more), "&format=raw");
    return address_of(a, mp3 || other_way ? "stream" : "download", id, more);
}
static char *cover_address(const account *a, const char *id, int side) {
    char more[24];
    snprintf(more, sizeof(more), "&size=%d", side);
    return address_of(a, "getCoverArt", id, more);
}
static void header(const account *a, char *text, size_t size) { (void)a; (void)size; *text = 0; }

const service subsonic = {
    .id = "subsonic", .name = "Navidrome", .about = "Also Gonic, Airsonic, LMS", .example = "192.168.1.20", .port = 4533,
    .reach = reach, .sign_in = sign_in, .key_name = "API key", .header = header, .answers = answers,
    .list = list, .songs = songs, .song = song_address, .cover = cover_address,
};
