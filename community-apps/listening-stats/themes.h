/* The looks to choose from in Settings. SPDX-License-Identifier: MIT */
#ifndef THEMES_H
#define THEMES_H
#include "y2ui.h"

typedef struct {
    const char *name;
    y2_look pages;                   /* for the toolkit's own pages, and y2_style for ours */
    uint32_t faint;                  /* lines, and places that are still empty */
    uint32_t strong;                 /* large numbers and the chosen bar */
    uint32_t bar;                    /* a bar that isn't chosen */
    uint32_t row, row_note, row_bar; /* the chosen row of a list */
    uint32_t heat[5];                /* when you listen: from nothing to the most */
    bool cut_out;                    /* cut-out letters, slanted shapes and a taped photo: cutout.c */
} theme;

extern const theme *look;
int theme_count(void);
void theme_use(int which);           /* the first one if there's no such theme */
#endif
