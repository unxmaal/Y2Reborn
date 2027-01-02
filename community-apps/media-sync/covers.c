/* One thread loads, the pages ask. Only what is in `all` is shared, under `lock`. SPDX-License-Identifier: MIT */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "covers.h"
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define KEPT 32
typedef struct {
    enum { EMPTY, WANTED, LOADING, THERE, NONE } state;
    const service *kind;
    account from;                    /* a copy: the server may be removed meanwhile */
    char id[128];
    int w, h;
    uint32_t *pixels;
    unsigned used;                   /* when it was asked for last */
} cover;
static cover all[KEPT];
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t wanted = PTHREAD_COND_INITIALIZER;
static bool came;
static unsigned now;

/* As much of the middle as has this form. */
static uint32_t *middle(uint32_t *pixels, int w, int h, int to_w, int to_h) {
    int wide = w, high = h;
    if ((int64_t)w * to_h > (int64_t)h * to_w) wide = (int)((int64_t)h * to_w / to_h); else high = (int)((int64_t)w * to_h / to_w);
    if (wide < 1 || high < 1) return NULL;
    int left = (w - wide) / 2, top = (h - high) / 2;
    for (int row = 0; row < high; row++)
        memmove(pixels + (size_t)row * (size_t)wide, pixels + (size_t)(top + row) * (size_t)w + left, (size_t)wide * sizeof(*pixels));
    return y2_resize(pixels, wide, high, to_w, to_h);
}
static uint32_t *load(y2_program *p, const cover *c) {
    char text[700], *body = NULL, *address = c->kind->cover(&c->from, c->id, (c->w > c->h ? c->w : c->h) * 2);
    size_t size = 0;
    int w = 0, h = 0;
    c->kind->header(&c->from, text, sizeof(text));
    const char *const headers[] = {text, NULL};
    int status = address ? y2_request(p, address, &(y2_ask){.headers = *text ? headers : NULL}, &body, &size) : -1;
    uint32_t *pixels = status == 200 ? y2_picture(body, size, &w, &h) : NULL, *out = pixels ? middle(pixels, w, h, c->w, c->h) : NULL;
    free(address); free(body); free(pixels);
    return out;
}
static void *work(void *with) {
    for (;;) {
        cover *next = NULL, job;
        pthread_mutex_lock(&lock);
        while (!next) {
            for (cover *c = all; c < all + KEPT; c++) if (c->state == WANTED && (!next || c->used > next->used)) next = c;
            if (!next) pthread_cond_wait(&wanted, &lock);
        }
        next->state = LOADING;
        job = *next;
        pthread_mutex_unlock(&lock);
        uint32_t *pixels = load(with, &job);
        pthread_mutex_lock(&lock);
        next->pixels = pixels;
        next->state = pixels ? THERE : NONE;
        came = true;
        pthread_mutex_unlock(&lock);
    }
    return NULL;
}
static bool started(y2_program *p) {
    static bool tried, good;
    pthread_t thread;
    if (!tried) good = !pthread_create(&thread, NULL, work, p);          /* it ends with the app */
    tried = true;
    return good;
}
static cover *find(const account *from, const char *id, int w, int h) {
    for (cover *c = all; c < all + KEPT; c++)
        if (c->state != EMPTY && c->w == w && c->h == h && !strcmp(c->id, id) && !strcmp(c->from.device, from->device)) return c;
    return NULL;
}
const uint32_t *cover_get(y2_program *p, const service *kind, const account *from, const char *id, int w, int h) {
    if (!*id || strlen(id) >= sizeof(all->id) || !started(p)) return NULL;
    pthread_mutex_lock(&lock);
    cover *c = find(from, id, w, h);
    if (!c) {
        for (cover *one = all; one < all + KEPT; one++) if (one->state != LOADING && (!c || one->used < c->used)) c = one;
        free(c->pixels);                 /* there is always one: only one is loading */
        *c = (cover){.state = WANTED, .kind = kind, .from = *from, .w = w, .h = h};
        snprintf(c->id, sizeof(c->id), "%s", id);
        pthread_cond_signal(&wanted);
    }
    c->used = ++now;
    const uint32_t *pixels = c->state == THERE ? c->pixels : NULL;
    pthread_mutex_unlock(&lock);
    return pixels;
}
bool cover_came(void) {
    pthread_mutex_lock(&lock);
    bool one = came;
    came = false;
    pthread_mutex_unlock(&lock);
    return one;
}
bool cover_waits(const account *from, const char *id, int w, int h) {
    pthread_mutex_lock(&lock);
    const cover *c = find(from, id, w, h);
    bool waits = c && (c->state == WANTED || c->state == LOADING);
    pthread_mutex_unlock(&lock);
    return waits;
}
