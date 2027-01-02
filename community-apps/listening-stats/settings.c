/* Themes, covers and how it counts. SPDX-License-Identifier: MIT */
#include "app.h"

static int about(app *a) {
    return y2_message(a->p, "About",
                      "A song counts once you heard half of it, or 4 minutes. Songs you skip before that don't.\n \n"
                      "Times are what you really heard.\n \n"
                      "Plays from before Reborn had its listening history are in its .scrobbler.log, if you had that on. They count "
                      "as whole songs.\n \n"
                      "Changed a cover? Choose Read Covers Again in Settings.\n \n"
                      "Nothing leaves the player.");
}

bool settings_page(app *a) {
    bool forgotten = false;
    for (int at = 0;;) {
        const y2_item items[] = {{"Theme", look->name}, {"Read Covers Again", forgotten ? "Done" : NULL}, {"About", NULL}};
        at = menu_page(a, "Settings", items, 3, at);
        if (at == Y2_MUST_END) return false;
        if (at == Y2_WENT_BACK) return true;
        if (at == 0) {                                            /* the next one, to see at once */
            a->theme = (a->theme + 1) % theme_count();
            theme_use(a->theme);
            settings_save(a);
        }
        if (at == 1) {                                            /* each is read when a page shows it */
            covers_forget(a);
            forgotten = true;
        }
        if (at == 2 && about(a) == Y2_MUST_END) return false;
    }
}
