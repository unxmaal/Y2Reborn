/* How text looks, with a piece of text beside it that changes at once. SPDX-License-Identifier: MIT */
#include "app.h"
#include "markup.h"
#include <string.h>

static const char sample[] = "<p>It was late in the evening when <i>K.</i> arrived. The village lay deep in snow.</p><p>He stood for a long time on the wooden "
                             "bridge that leads from the main road to the village, and looked up into what seemed to be empty.</p>";

static void draw_sample(y2_program *p, void *with, int row) {
    const shelf *s = with;
    (void)row;
    chapter c = {0};
    layout l = {0};
    y2_round(p, 268, 42, 202, 308, 16, 0xFF000000u | papers[s->as.paper].paper);
    read_document(&c, sample, sizeof(sample) - 1, "", NULL);
    lay_out(&l, &c, NULL, (area){Y2_CARD_X, Y2_CARD_Y, Y2_CARD_W + 4, Y2_CARD_END - Y2_CARD_Y}, s->as);
    draw_page(p, &l, &c, NULL, 0);
    layout_free(&l);
    chapter_free(&c);
}
void look_page(shelf *s) {
    for (int at = 0;;) {
        taste *as = &s->as;
        const y2_row rows[] = {{.label = "Text Size", .note = size_names[as->size]}, {.label = "Font", .note = family_names[as->family]},
                               {.label = "Line Spacing", .note = spacing_names[as->spacing]}, {.label = "Page", .note = papers[as->paper].name}};
        at = y2_halves_menu(s->p, &(y2_halves){.title = "Text", .rows = rows, .count = 4, .card = draw_sample, .with = s}, at);
        if (!answered(s, at)) return;
        if (at == 0) as->size = (as->size + 1) % SIZES;
        if (at == 1) as->family = (as->family + 1) % FAMILIES;
        if (at == 2) as->spacing = (as->spacing + 1) % SPACINGS;
        if (at == 3) as->paper = (as->paper + 1) % PAPERS;
        save_taste(s);
    }
}
