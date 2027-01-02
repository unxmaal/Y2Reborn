/* SPDX-License-Identifier: MIT */
#define _GNU_SOURCE
#include "app.h"
#include "y2json.h"
#include <stdio.h>
#include <stdlib.h>
#include <time.h>

int today(const app *a) { return day_of(a->now); }
int first_day(const app *a) {
    int days = periods[a->period].days;
    if (days) return today(a) - days + 1;
    return a->plays.count ? day_of(a->plays.all[0].at) : today(a);
}
span plays_now(const app *a) { return history_days(&a->plays, first_day(a), today(a)); }

void settings_load(app *a) {
    char *text = y2_load(a->p, "settings", NULL);
    y2_json *all = text ? y2_json_read(text) : NULL;
    int64_t which = y2_json_number(all, "period");
    a->theme = (int)y2_json_number(all, "theme");                 /* 0 in settings from before there were any */
    if (a->theme < 0 || a->theme >= theme_count()) a->theme = 0;
    theme_use(a->theme);
    a->period = all && which >= 0 && which < PERIODS ? (int)which : 1;
    y2_json_free(all);
    free(text);
}
void settings_save(app *a) {
    char text[60];
    int size = snprintf(text, sizeof(text), "{\"period\":%d,\"theme\":%d}", a->period, a->theme);
    y2_save(a->p, "settings", text, (size_t)size);
}

did next(app *a, int *at, int count, bool has_period, int ms) {
    y2_event e = y2_wait(a->p, ms);
    if (e.kind == Y2_END) return DID_END;
    if (e.kind == Y2_REDRAW) return DID_REDRAW;
    if (e.kind == Y2_RELEASED && e.button == Y2_BACK) return DID_BACK;
    if (e.kind != Y2_PRESSED) return DID_NOTHING;
    int step = e.button == Y2_WHEEL_ON ? 1 : e.button == Y2_WHEEL_BACK ? -1 : 0;
    if (step && *at + step >= 0 && *at + step < count) { *at += step; return DID_MOVE; }
    int turn = e.button == Y2_NEXT ? 1 : e.button == Y2_PREVIOUS ? -1 : 0;
    if (turn && has_period && a->period + turn >= 0 && a->period + turn < PERIODS) {
        a->period += turn;
        settings_save(a);
        return DID_PERIOD;
    }
    return e.button == Y2_SELECT ? DID_SELECT : DID_NOTHING;
}

void time_text(int64_t seconds, char *text, size_t size) {
    int minutes = (int)(seconds / 60), hours = minutes / 60;
    if (hours >= 100) snprintf(text, size, "%d h", hours);
    else if (hours) snprintf(text, size, "%dh %dm", hours, minutes % 60);
    else snprintf(text, size, "%d min", minutes);
}
void day_text(int day, const char *format, char *text, size_t size) {
    time_t at = (time_t)day * 86400;
    struct tm parts;
    if (!gmtime_r(&at, &parts) || !strftime(text, size, format, &parts)) *text = 0;
}
void ago_text(int64_t seconds, char *text, size_t size) {
    int minutes = (int)(seconds / 60);
    if (minutes < 1) snprintf(text, size, "now");
    else if (minutes < 60) snprintf(text, size, "%d min ago", minutes);
    else if (minutes < 48 * 60) snprintf(text, size, "%d h ago", minutes / 60);
    else snprintf(text, size, "%d days ago", minutes / 1440);
}
