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
#define KINDS 16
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

static void draw_code(y2_program *p, const char *title, const char *code, const service *kind) {
    char apart[20];                      /* "482 913" is easier to read */
    int length = (int)strlen(code);
    snprintf(apart, sizeof(apart), "%.*s %s", length / 2, code, code + length / 2);
    y2_page(p, title, true);
    y2_write(p, 40, 50, 400, "Enter this code on your phone", Y2_R13, Y2_MUTED, Y2_MIDDLE);
    y2_write(p, 40, 70, 400, length == 6 ? apart : code, Y2_S46, Y2_TEXT, Y2_MIDDLE);
    y2_round(p, 56, 152, 368, 104, 16, Y2_GLASS_FAINT);
    for (int i = 0; i < 3; i++) {
        char number[2] = {(char)('1' + i)};
        y2_round(p, 72, 165 + i * 28, 22, 22, 11, Y2_GLASS);
        y2_write(p, 72, 167 + i * 28, 22, number, Y2_S13, Y2_TEXT, Y2_MIDDLE);
        y2_write(p, 106, 167 + i * 28, 306, kind->code_steps[i], Y2_R13, Y2_TEXT, Y2_LEFT);
    }
    y2_write(p, 40, 270, 400, "Waiting for you…", Y2_R13, Y2_MUTED, Y2_MIDDLE);
    y2_button(p, 150, 308, 180, "Use Password", true);
    y2_present(p);
}
/* The code is on the screen until the owner approved it. 0, Y2_WENT_BACK, Y2_MUST_END, or 1: another way. */
static int code_page(app *a, const service *kind, account *at, const char *name) {
    char code[16], secret[200];
    y2_working(a->p, "Asking for a code…", -1);
    const char *problem = kind->ask_code(a->p, at, code, secret);
    if (problem) return 1;
    for (int64_t asked = y2_ms(), draw = 1;;) {
        if (draw) draw_code(a->p, name, code, kind);
        y2_event e = y2_wait(a->p, 250);
        draw = e.kind == Y2_REDRAW;
        if (e.kind == Y2_END) return Y2_MUST_END;
        if (e.kind == Y2_RELEASED && e.button == Y2_BACK) return Y2_WENT_BACK;
        if (e.kind == Y2_PRESSED && e.button == Y2_SELECT) return 1;
        if (e.kind != Y2_NOTHING || y2_ms() - asked < 3000) continue;
        asked = y2_ms();
        approval now = kind->approved(a->p, at, secret);
        if (now == APPROVED) return 0;
        if (now == REFUSED) return say(a, "Not Signed In", "The code is no longer good. Get a new one, or use your password.") ? 1 : Y2_MUST_END;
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
        if (problem && !say(a, "Not Signed In", problem)) break;
    }
    explicit_bzero(secret, sizeof(secret));
    return good;
}
bool sign_in_page(app *a, const service *kind, account *at) {
    char name[100];
    int said = kind->ask_code ? code_page(a, kind, at, kind->name) : 1;
    return said == 1 ? password_page(a, kind, at, false, name) : answered(a, said);
}

/* ---- Adding ---- */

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
        if (!say(a, "Not Connected", NOBODY)) return false;
    }
}
/* What can be added: a server found near by, or any of a kind. */
typedef struct { const service *kind; const nearby *near; } offer;
typedef struct { nearby near[NEARBY]; offer all[NEARBY + KINDS]; int count; } offers;

static void offer_card(y2_program *p, void *with, int row) {
    const offer *o = &((const offers *)with)->all[row];
    int y = y2_write_lines(p, Y2_CARD_X, Y2_CARD_Y, Y2_CARD_W, 2, o->near ? o->near->name : o->kind->name, Y2_S15, Y2_TEXT, Y2_LEFT) + 4;
    if (o->near) y = y2_write_lines(p, Y2_CARD_X, y, Y2_CARD_W, 2, o->near->url, Y2_R11, Y2_MUTED, Y2_LEFT) + 4;
    const char *how = !o->kind->ask_code ? "The player shows a QR code. Scan it with your phone, and type the address, user and password there."
                    : o->near ? "The player shows a code. Approve it on your phone, so there is no password to type."
                              : "For a server that wasn't found in your Wi-Fi. You type its address on your phone, then approve a code.";
    y2_write_lines(p, Y2_CARD_X, y + 6, Y2_CARD_W, 9, how, Y2_R13, Y2_MUTED, Y2_LEFT);
}
static void find_offers(app *a, offers *o) {
    int found = 0;
    y2_working(a->p, "Looking for servers in your Wi-Fi…", -1);
    for (int i = 0; services[i]; i++) {
        int count = services[i]->search ? services[i]->search(a->p, o->near + found, NEARBY - found) : 0;
        for (int k = 0; k < count; k++) o->all[o->count++] = (offer){services[i], &o->near[found++]};
    }
    for (int i = 0; services[i] && i < KINDS; i++) o->all[o->count++] = (offer){services[i], NULL};
}
/* NULL: leave. */
static const offer *choose_offer(app *a, offers *o) {
    y2_row rows[NEARBY + KINDS];
    for (int i = 0; i < o->count; i++) {
        const offer *one = &o->all[i];
        rows[i] = one->near ? (y2_row){one->near->name, "Found in your Wi-Fi", Y2_ICON_SERVER, Y2_TILE_PURPLE, true}
                            : (y2_row){one->kind->name, one->kind->about, one->kind->search ? Y2_ICON_SEARCH : Y2_ICON_SERVER,
                                       one->kind->search ? Y2_TILE_GREY : Y2_TILE_TEAL, true};
    }
    int row = y2_halves_menu(a->p, &(y2_halves){.title = "Add Server", .first_page = !a->count, .rows = rows, .count = o->count, .card = offer_card, .with = o}, 0);
    return answered(a, row) ? &o->all[row] : NULL;
}
static bool set_up(app *a, const offer *o, account *at, char name[100]) {
    bool there = false;
    if (o->near) {
        y2_working(a->p, "Connecting…", -1);
        snprintf(at->url, sizeof(at->url), "%s", o->near->url);
        there = o->kind->reach(a->p, at, name);
        if (!there) { snprintf(at->url, sizeof(at->url), "%s", o->near->other_url); there = o->kind->reach(a->p, at, name); }
        if (!there) *at->url = 0;
        if (!there && !say(a, o->near->name, "This server was found, but doesn't answer. Enter its address.")) return false;
    }
    if (!o->kind->ask_code) return password_page(a, o->kind, at, !there, name);
    return (there || address_page(a, o->kind, at, name)) && sign_in_page(a, o->kind, at);
}
void add_page(app *a) {
    offers o = {0};
    char name[100] = "", text[240];
    account at = {0};
    unsigned char random[16];
    if (a->count == SERVERS) { say(a, "Add Server", "There are as many servers as this app can keep. Remove one first."); return; }
    find_offers(a, &o);
    const offer *chosen = choose_offer(a, &o);
    if (!chosen || getrandom(random, sizeof(random), 0) != (ssize_t)sizeof(random)) return;
    for (int i = 0; i < 16; i++) snprintf(at.device + 2 * i, 3, "%02x", random[i]);
    if (!set_up(a, chosen, &at, name)) return;
    const server *s = add_server(a, chosen->kind, &at, name);
    if (!s) { say(a, "Add Server", NO_MEMORY); return; }
    snprintf(text, sizeof(text), "You are signed in to %s. Now choose the music you want on the player.", s->name);
    say(a, "Connected", text);
}
