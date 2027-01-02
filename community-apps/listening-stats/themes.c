/* SPDX-License-Identifier: MIT */
#include "themes.h"

static const theme themes[] = {
    {.name = "Classic",
     .pages = {.background = 0x101418, .text = 0xffffff, .dim = 0x8a949e, .accent = 0x4fd1c5, .on_accent = 0x101418},
     .faint = 0x2a323a, .strong = 0x4fd1c5, .bar = 0x2c6f6c,
     .row = 0x232c34, .row_note = 0x8a949e, .row_bar = 0x4fd1c5,
     .heat = {0x1b2228, 0x1f4a4a, 0x2f7f7a, 0x40aba1, 0x7fe8dc}},
    {.name = "Ransom Note",
     .pages = {.background = 0x0c0b0d, .text = 0xf5f1e6, .dim = 0xa39e95, .accent = 0xe60012, .on_accent = 0xffffff},
     .faint = 0x2b292d, .strong = 0xffd400, .bar = 0xe60012,
     .row = 0xe60012, .row_note = 0xffe3dd, .row_bar = 0xffd400,
     .heat = {0x1d1b1f, 0x560a11, 0x9a0410, 0xe60012, 0xff7a6b},
     .cut_out = true},
};
const theme *look = themes;

int theme_count(void) { return sizeof(themes) / sizeof(*themes); }
void theme_use(int which) {
    look = &themes[which >= 0 && which < theme_count() ? which : 0];
    y2_style = look->pages;
}
