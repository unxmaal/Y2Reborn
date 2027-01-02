/* Books: reads EPUB, FB2, HTML, Markdown and plain text. SPDX-License-Identifier: MIT */
#include "app.h"
#include <stdio.h>

int main(void) {
    shelf s = {.p = y2_open()};
    if (!s.p) { perror("y2_open"); return 1; }
    if (!y2_reborn(s.p) || !type_open()) { perror("fonts"); y2_close(s.p); return 1; }
    load_shelf(&s);
    look_for_books(&s);
    library(&s);
    y2_close(s.p);
    return 0;
}
