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
/* "2019 · 1 h 42 min", of what is known. */
static void about_video(const y2_json *one, char *text, size_t size) {
    int year = (int)y2_json_number(one, "ProductionYear"), minutes = (int)(y2_json_number(one, "RunTimeTicks") / 600000000);
    char when[12] = "", long_[24] = "";
    if (year > 0) snprintf(when, sizeof(when), "%d", year);
    if (minutes >= 60) snprintf(long_, sizeof(long_), "%d h %d min", minutes / 60, minutes % 60);
    else if (minutes > 0) snprintf(long_, sizeof(long_), "%d min", minutes);
    snprintf(text, size, "%s%s%s", when, *when && *long_ ? " · " : "", long_);
}
static entry row_of(group g, const y2_json *one) {
    char text[80] = "";
    const char *id = y2_json_text(one, "Id"), *about = text;
    if (g == PLAYLISTS) count_text(text, sizeof(text), y2_json_number(one, "ChildCount"), "song");
    if (g == ALBUMS) about = y2_json_text(one, "AlbumArtist");
    if (g == MOVIES) about_video(one, text, sizeof(text));
    if (g == SHOWS) count_text(text, sizeof(text), y2_json_number(one, "ChildCount"), "season");
    entry row = an_entry(id, y2_json_text(one, "Name"), about, *y2_json_text(one, "ImageTags.Primary") ? id : "");
    if (g == MOVIES) row.ms = y2_json_number(one, "RunTimeTicks") / 10000;
    if (g != SHOWS) return row;
    int64_t unseen = y2_json_number(one, "UserData.UnplayedItemCount");
    count_text(row.more, sizeof(row.more) - 24, y2_json_number(one, "RecursiveItemCount"), "episode");
    if (*row.more && unseen > 0) snprintf(row.more + strlen(row.more), 24, ", %d unwatched", (int)unseen);
    else if (*row.more) strcat(row.more, ", all watched");
    return row;
}
static const char *list(y2_program *p, const account *a, group g, const char *search, int start, entry **found, int *count, bool *more) {
    static const char *const kinds[GROUPS] = {"&includeItemTypes=Playlist&mediaTypes=Audio&recursive=true&sortBy=SortName&fields=ChildCount", "&sortBy=SortName",
                                              "&includeItemTypes=MusicAlbum&recursive=true&sortBy=SortName",
                                              "&includeItemTypes=Movie&recursive=true&sortBy=SortName",
                                              "&includeItemTypes=Series&recursive=true&sortBy=SortName&fields=ChildCount,RecursiveItemCount"};
    char which[900], *word = y2_url_text(search);
    entries to = {0};
    y2_json *answer;
    *found = NULL; *count = 0; *more = false;
    if (!word) return NO_MEMORY;
    snprintf(which, sizeof(which), "%s&enableImageTypes=Primary&imageTypeLimit=1%s%s", kinds[g], *word ? "&searchTerm=" : "", word);
    free(word);
    const char *problem = page(p, a, g == ARTISTS ? "/Artists/AlbumArtists" : "/Items", which, start, &answer);
    int seen = 0;
    for (const y2_json *one = y2_json_first(y2_json_at(answer, "Items")); one && !problem; one = y2_json_next(one), seen++) {
        entry row = row_of(g, one);
        if (!entries_add(&to, &row)) problem = NO_MEMORY;
    }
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
typedef struct { bool in_playlist; take_song take; void *with; } taking;
static void hand_over(const y2_json *one, void *to) {
    char kind[12];
    const taking *all = to;
    const y2_json *source = y2_json_first(y2_json_at(one, "MediaSources"));
    const char *artist = y2_json_text(one, "AlbumArtist"), *cover = y2_json_text(one, "AlbumPrimaryImageTag");
    if (strcmp(y2_json_text(one, "Type"), "Audio")) return;
    if (!*artist) artist = y2_json_text(y2_json_first(y2_json_at(one, "Artists")), NULL);
    all->take(all->with, &(song){
        .id = y2_json_text(one, "Id"), .title = y2_json_text(one, "Name"), .artist = artist, .album = y2_json_text(one, "Album"),
        .kind = kind_of(source, kind), .cover = *cover ? y2_json_text(one, "AlbumId") : "",
        .track = (int)y2_json_number(one, "IndexNumber"), .disc = (int)y2_json_number(one, "ParentIndexNumber"),
        .size = y2_json_number(source, "Size"), .ms = y2_json_number(one, "RunTimeTicks") / 10000, .in_playlist = all->in_playlist});
}
/* Each item on all pages of `which`. */
static const char *each_item(y2_program *p, const account *a, const char *path, const char *which,
                             void (*item)(const y2_json *, void *with), void *with) {
    for (int64_t start = 0, all = 1; start < all;) {
        y2_json *answer;
        int64_t seen = 0;
        const char *problem = page(p, a, path, which, (int)start, &answer);
        for (const y2_json *one = y2_json_first(y2_json_at(answer, "Items")); one; one = y2_json_next(one), seen++)
            item(one, with);
        all = y2_json_number(answer, "TotalRecordCount");
        y2_json_free(answer);
        if (problem) return problem;
        start += seen;
        if (!seen && start < all) return "The server's list ended early. Try again.";
    }
    return NULL;
}
static const char *all_songs(y2_program *p, const account *a, const char *path, const char *which, bool in_playlist, take_song take, void *with) {
    return each_item(p, a, path, which, hand_over, &(taking){in_playlist, take, with});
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

/* ---- Movies and episodes ---- */

static const y2_json *track_at(const y2_json *source, int64_t index) {
    for (const y2_json *one = y2_json_first(y2_json_at(source, "MediaStreams")); one; one = y2_json_next(one))
        if (y2_json_number(one, "Index") == index) return one;
    return NULL;
}
/* The first of a type; "Video" or "Audio". */
static const y2_json *track_of(const y2_json *source, const char *type) {
    for (const y2_json *one = y2_json_first(y2_json_at(source, "MediaStreams")); one; one = y2_json_next(one))
        if (!strcmp(y2_json_text(one, "Type"), type)) return one;
    return NULL;
}
/* A number that may be missing where 0 means something. */
static int index_of(const y2_json *source, const char *path) { return y2_json_at(source, path) ? (int)y2_json_number(source, path) : -1; }
static const char *video_kind(const y2_json *source, char kind[12]) {
    const char *said = y2_json_text(source, "Container");
    if (strstr(said, "mp4") || strstr(said, "mov")) return "mp4";
    if (strstr(said, "matroska") || strstr(said, "mkv")) return "mkv";
    snprintf(kind, 12, "%.*s", (int)(strcspn(said, ",") < 11 ? strcspn(said, ",") : 11), said);
    return kind;
}
typedef struct { take_video take; void *with; int count; } watching;
static void hand_video(const y2_json *one, void *to) {
    watching *all = to;
    char kind[12];
    const char *id = y2_json_text(one, "Id"), *type = y2_json_text(one, "Type");
    const y2_json *sources = y2_json_at(one, "MediaSources"), *source = y2_json_first(sources);
    bool episode = !strcmp(type, "Episode");
    if ((!episode && strcmp(type, "Movie")) || !source) return;         /* an episode that isn't there yet has no source */
    /* Of several versions the one that is meant when only the movie is named. */
    for (const y2_json *other = source; other; other = y2_json_next(other)) if (!strcmp(y2_json_text(other, "Id"), id)) source = other;
    int heard = index_of(source, "DefaultAudioStreamIndex"), read = index_of(source, "DefaultSubtitleStreamIndex");
    const y2_json *picture = track_of(source, "Video"), *first = track_of(source, "Audio"), *sound = heard >= 0 ? track_at(source, heard) : first;
    bool text = read >= 0 && y2_json_number(track_at(source, read), "IsTextSubtitleStream") == 1;
    all->count++;
    all->take(all->with, &(video){
        .id = id, .title = y2_json_text(one, "Name"), .show = episode ? y2_json_text(one, "SeriesName") : "",
        .year = (int)y2_json_number(one, "ProductionYear"), .season = (int)y2_json_number(one, "ParentIndexNumber"),
        .episode = (int)y2_json_number(one, "IndexNumber"), .kind = video_kind(source, kind),
        .picture = y2_json_text(picture, "Codec"), .sound = y2_json_text(sound, "Codec"),
        .simple = y2_json_number(picture, "BitDepth") == 8 && y2_json_number(picture, "IsInterlaced") != 1,
        .width = (int)y2_json_number(picture, "Width"), .height = (int)y2_json_number(picture, "Height"),
        .kbits = (int)(y2_json_number(source, "Bitrate") / 1000), .size = y2_json_number(source, "Size"),
        .ms = y2_json_number(one, "RunTimeTicks") / 10000, .sound_track = heard, .other_sound = sound != first,
        .subtitles = text ? read : -1, .cover = *y2_json_text(one, "ImageTags.Primary") ? id : *y2_json_text(one, "SeriesPrimaryImageTag") ? y2_json_text(one, "SeriesId") : "",
        .seen = y2_json_number(one, "UserData.Played") == 1});
}
static const char *videos(y2_program *p, const account *a, group g, const char *id, take_video take, void *with) {
    char text[400], *coded = y2_url_text(id);
    watching to = {.take = take, .with = with};
    const char *problem = coded ? NULL : NO_MEMORY;
    if (!problem && g == SHOWS) {
        problem = still_there(p, a, coded);
        snprintf(text, sizeof(text), "/Shows/%s/Episodes", coded);
        if (!problem) problem = each_item(p, a, text, "&fields=MediaSources", hand_video, &to);
    } else if (!problem) {
        snprintf(text, sizeof(text), "&fields=MediaSources&ids=%s", coded);
        problem = each_item(p, a, "/Items", text, hand_video, &to);
        if (!problem && !to.count) problem = GONE;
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
static char *cover_address(const account *a, const char *id, int side) {
    char after[80];
    snprintf(after, sizeof(after), "/Images/Primary?maxWidth=%d&maxHeight=%d&format=Jpg", side, side);
    return address_of(a, "/Items/", id, after);
}

static char *video_address(const account *a, const char *id, int sound_track, int kbits, bool other_way) {
    char after[500], track[40] = "";
    int sound = kbits >= 700 ? 128 : 96;
    if (!kbits) return other_way ? address_of(a, "/Videos/", id, "/stream?static=true") : address_of(a, "/Items/", id, "/Download");
    if (other_way) return NULL;
    if (sound_track >= 0) snprintf(track, sizeof(track), "&audioStreamIndex=%d", sound_track);
    /* With a number of its own each time: else the server could give what is left of a conversion that broke. */
    snprintf(after, sizeof(after), "/stream.mp4?mediaSourceId=%s&deviceId=%s&playSessionId=%s%lld&videoCodec=h264&audioCodec=aac&maxWidth=480&maxHeight=360"
             "&maxFramerate=30&videoBitRate=%d&audioBitRate=%d&maxAudioChannels=2&subtitleMethod=Drop%s", id, a->device, a->device, (long long)y2_ms(),
             (kbits - sound) * 1000, sound * 1000, track);
    return address_of(a, "/Videos/", id, after);
}
static char *subtitles_address(const account *a, const char *id, int which) {
    char after[200];
    snprintf(after, sizeof(after), "/%.150s/Subtitles/%d/Stream.srt", id, which);
    return address_of(a, "/Videos/", id, after);
}

const service jellyfin = {
    .id = "jellyfin", .name = "Jellyfin", .about = "Enter the address", .example = "192.168.1.20", .port = PORT,
    .search = search, .reach = reach, .ask_code = ask_code, .approved = approved,
    .code_steps = {"Open Jellyfin on your phone or computer", "Open your profile, then Quick Connect", "Enter the code and approve it"},
    .sign_in = sign_in, .sign_out = sign_out, .header = header, .answers = answers,
    .list = list, .songs = songs, .song = song_address, .cover = cover_address,
    .videos = videos, .video = video_address, .subtitles = subtitles_address,
};
