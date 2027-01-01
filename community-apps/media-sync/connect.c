/* Adding a server and signing in, the easiest way first: find it, approve a code, write on the phone, write here.
 * SPDX-License-Identifier: MIT */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "app.h"
#include "y2phone.h"
#include <arpa/inet.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/random.h>

#define NEARBY 10
static const char NOBODY[] = "No server answers at this address. Check it, and that the player's Wi-Fi reaches it.";

/* ---- The address ---- */

static bool try_url(app *a, const service *kind, account *at, const char *before, const char *host, int port, const char *rest, char name[100]) {
    char number[12] = "";
    if (port) snprintf(number, sizeof(number), ":%d", port);
    int size = snprintf(at->url, sizeof(at->url), "%s%s%s%s", before, host, number, rest);
    return (size_t)size < sizeof(at->url) && kind->reach(a->p, at, name);
}
/* `written` as an owner writes it: perhaps without http:// or the port. */
static bool find_url(app *a, const service *kind, account *at, const char *written, char name[100]) {
    char text[300], host[300];
    struct in_addr number;
    snprintf(text, sizeof(text), "%s", written + strspn(written, " "));
    for (size_t n = strlen(text); n && strchr("/ ", text[n - 1]);) text[--n] = 0;
    if (!*text) return false;
    if (strstr(text, "://")) return try_url(a, kind, at, "", text, 0, "", name);
    size_t length = strcspn(text, "/");
    snprintf(host, sizeof(host), "%.*s", (int)length, text);
    const char *rest = text + length;
    bool port = strchr(host, ':'), at_home = inet_aton(host, &number) || !strchr(host, '.');
    if (port) return try_url(a, kind, at, "http://", host, 0, rest, name) || try_url(a, kind, at, "https://", host, 0, rest, name);
    /* At home it is most likely the usual port; on the internet, https. */
    if (at_home && try_url(a, kind, at, "http://", host, kind->port, rest, name)) return true;
    if (try_url(a, kind, at, "https://", host, 0, rest, name)) return true;
    return (!at_home && try_url(a, kind, at, "http://", host, kind->port, rest, name)) || try_url(a, kind, at, "http://", host, 0, rest, name);
}

/* ---- Signing in ---- */

/* The code is on the screen until the owner approved it. 0, Y2_WENT_BACK, Y2_MUST_END, or 1: another way. */
static int code_page(app *a, const service *kind, account *at) {
    char code[16], secret[200], text[400];
    y2_working(a->p, "Asking for a code…", -1);
    const char *problem = kind->ask_code(a->p, at, code, secret);
    if (problem) return 1;
    for (int64_t asked = y2_ms(), draw = 1;;) {
        if (draw) {
            y2_fill(a->p, 0, 0, y2_width(a->p), y2_height(a->p), y2_style.background);
            y2_text(a->p, 24, 16, "Approve this player", y2_style.text);
            y2_text_sized(a->p, (y2_width(a->p) - y2_text_width(code, Y2_LARGE)) / 2, 74, code, y2_style.accent, Y2_LARGE);
            snprintf(text, sizeof(text), "%s", kind->code_on);
            int y = 74 + y2_line_height(Y2_LARGE) + 24;
            for (const char *s = text; *s; y += y2_line_height(Y2_NORMAL)) {
                char part[200];
                size_t length = y2_text_fit(s, y2_width(a->p) - 48, Y2_NORMAL);
                snprintf(part, sizeof(part), "%.*s", (int)length, s);
                y2_text(a->p, 24, y, part, y2_style.text);
                s += length;
                if (*s == ' ') s++;
            }
            y2_text_sized(a->p, 24, y2_height(a->p) - 30, "Select: use a password instead", y2_style.dim, Y2_SMALL);
            y2_present(a->p);
        }
        y2_event e = y2_wait(a->p, 250);
        draw = e.kind == Y2_REDRAW;
        if (e.kind == Y2_END) return Y2_MUST_END;
        if (e.kind == Y2_RELEASED && e.button == Y2_BACK) return Y2_WENT_BACK;
        if (e.kind == Y2_PRESSED && e.button == Y2_SELECT) return 1;
        if (e.kind != Y2_NOTHING || y2_ms() - asked < 3000) continue;
        asked = y2_ms();
        approval now = kind->approved(a->p, at, secret);
        if (now == APPROVED) return 0;
        if (now == REFUSED) return say(a, "Not signed in", "The code is no longer good. Get a new one, or use your password.") ? 1 : Y2_MUST_END;
    }
}
static bool write_here(app *a, const service *kind, const y2_field *fields, int count) {
    for (int i = 0; i < count; i++) {
        char title[120];
        bool key = i == count - 1 && kind->key_name && !*fields[i - 1].text;
        snprintf(title, sizeof(title), "%s", key ? kind->key_name : fields[i].label);
        if (!answered(a, y2_enter_text(a->p, title, fields[i].text, fields[i].size))) return false;
    }
    return true;
}
/* On the phone, or here when the owner wants that or there is no way. */
static bool fill_in(app *a, const service *kind, const char *title, const y2_field *fields, int count) {
    int said = y2_phone_form(a->p, title, fields, count);
    if (said == Y2_WRITE_HERE || said == Y2_NO_WIFI) return write_here(a, kind, fields, count);
    return answered(a, said);
}
static bool password_page(app *a, const service *kind, account *at, bool with_address, char name[100]) {
    char url[300] = "", user[100], secret[200] = "", user_label[80];
    bool good = false;
    snprintf(url, sizeof(url), "%s", at->url); snprintf(user, sizeof(user), "%s", at->user);
    if (kind->key_name) snprintf(user_label, sizeof(user_label), "Username (empty for an %s)", kind->key_name);
    else snprintf(user_label, sizeof(user_label), "Username");
    const y2_field fields[] = {{"Server address", kind->example, false, false, url, sizeof(url)},
                               {user_label, NULL, false, kind->key_name != NULL, user, sizeof(user)},
                               {kind->key_name ? "Password or key" : "Password", NULL, true, !kind->key_name, secret, sizeof(secret)}};
    while (!good && !a->end && fill_in(a, kind, kind->name, fields + !with_address, 3 - !with_address)) {
        y2_working(a->p, "Signing in…", -1);
        const char *problem = with_address && !find_url(a, kind, at, url, name) ? NOBODY : kind->sign_in(a->p, at, user, secret);
        explicit_bzero(secret, sizeof(secret));
        good = !problem;
        if (problem && !say(a, "Not signed in", problem)) break;
    }
    explicit_bzero(secret, sizeof(secret));
    return good;
}
bool sign_in_page(app *a, const service *kind, account *at) {
    char name[100];
    int said = kind->ask_code ? code_page(a, kind, at) : 1;
    return said == 1 ? password_page(a, kind, at, false, name) : answered(a, said);
}

/* ---- Adding ---- */

/* A server near by into `at`, or `*write`: its address has to be written. False: leave. */
static bool choose_nearby(app *a, const service *kind, account *at, char name[100], bool *write) {
    nearby found[NEARBY];
    y2_item items[NEARBY + 1];
    y2_working(a->p, "Looking for servers in your Wi-Fi…", -1);
    int count = kind->search(a->p, found, NEARBY);
    *write = !count;
    if (!count) return true;
    for (int i = 0; i < count; i++) items[i] = (y2_item){.label = found[i].name, .note = NULL};
    items[count] = (y2_item){.label = "Another address", .note = NULL};
    int at_row = y2_menu(a->p, "Which server?", items, count + 1, 0);
    if (!answered(a, at_row)) return false;
    *write = at_row == count;
    if (*write) return true;
    y2_working(a->p, "Connecting…", -1);
    snprintf(at->url, sizeof(at->url), "%s", found[at_row].url);
    if (kind->reach(a->p, at, name)) return true;
    snprintf(at->url, sizeof(at->url), "%s", found[at_row].other_url);
    if (kind->reach(a->p, at, name)) return true;
    *at->url = 0;
    *write = true;
    return say(a, found[at_row].name, "This server was found, but doesn't answer. Write its address.");
}
/* Only the address; then the code is next. */
static bool address_page(app *a, const service *kind, account *at, char name[100]) {
    char url[300] = "";
    const y2_field field = {"Server address", kind->example, false, false, url, sizeof(url)};
    for (;;) {
        int said = y2_phone_form(a->p, kind->name, &field, 1);
        if (said == Y2_WRITE_HERE || said == Y2_NO_WIFI) said = y2_enter_text(a->p, field.label, url, sizeof(url));
        if (!answered(a, said)) return false;
        y2_working(a->p, "Connecting…", -1);
        if (find_url(a, kind, at, url, name)) return true;
        if (!say(a, "Not connected", NOBODY)) return false;
    }
}
static bool set_up(app *a, const service *kind, account *at, char name[100]) {
    bool write = true;
    if (kind->search && !choose_nearby(a, kind, at, name, &write)) return false;
    if (!kind->ask_code) return password_page(a, kind, at, write, name);
    return (!write || address_page(a, kind, at, name)) && sign_in_page(a, kind, at);
}
void add_page(app *a) {
    y2_item items[16];
    int count = 0;
    char name[100] = "", text[240];
    account at = {0};
    unsigned char random[16];
    for (; services[count] && count < 16; count++) items[count] = (y2_item){.label = services[count]->name, .note = services[count]->about};
    if (a->count == SERVERS) { say(a, "Add server", "There are as many servers as this app can keep. Remove one first."); return; }
    int row = y2_menu(a->p, "Which kind of server?", items, count, 0);
    if (!answered(a, row)) return;
    if (getrandom(random, sizeof(random), 0) != (ssize_t)sizeof(random)) return;
    for (int i = 0; i < 16; i++) snprintf(at.device + 2 * i, 3, "%02x", random[i]);
    if (!set_up(a, services[row], &at, name)) return;
    const server *s = add_server(a, services[row], &at, name);
    if (!s) { say(a, "Add server", NO_MEMORY); return; }
    snprintf(text, sizeof(text), "You are signed in to %s. Now choose the music you want on the player.", s->name);
    say(a, "Connected", text);
}
