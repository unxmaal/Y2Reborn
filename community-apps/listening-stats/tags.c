/* SPDX-License-Identifier: MIT */
#include "tags.h"
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static uint32_t big(const uint8_t *b) { return (uint32_t)b[0] << 24 | b[1] << 16 | b[2] << 8 | b[3]; }
/* ID3 writes its sizes with seven bits a byte. */
static uint32_t sevens(const uint8_t *b) { return (uint32_t)(b[0] & 127) << 21 | (b[1] & 127) << 14 | (b[2] & 127) << 7 | (b[3] & 127); }

/* The picture at the end of `block`, moved to its beginning: the block becomes the picture's file. */
static char *only_picture(uint8_t *block, uint32_t at, uint32_t length, size_t *size) {
    memmove(block, block + at, length);
    *size = length;
    return (char *)block;
}

/* kind, length and name of its type, length and text of a description, four numbers, length, picture */
static char *flac_picture(uint8_t *block, uint32_t size, size_t *picture) {
    uint32_t at = 4;
    for (int i = 0; i < 2; i++) {
        if (at + 4 > size || big(block + at) > size - at - 4) return NULL;
        at += 4 + big(block + at);
    }
    if (size - at < 20 || big(block + at + 16) > size - at - 20) return NULL;
    return only_picture(block, at + 20, big(block + at + 16), picture);
}
static char *flac_cover(FILE *file, size_t *size) {
    for (uint8_t head[4]; fread(head, 1, 4, file) == 4;) {
        uint32_t length = big(head) & 0xFFFFFF;
        if ((head[0] & 127) != 6) {
            if (head[0] & 128 || fseek(file, length, SEEK_CUR)) return NULL;
            continue;
        }
        uint8_t *block = malloc(length + 1);
        char *picture = block && fread(block, 1, length, file) == length ? flac_picture(block, length, size) : NULL;
        if (!picture) free(block);
        return picture;
    }
    return NULL;
}

/* how the text is written, name of its type, 0, kind, description, 0 (two of them in wide text), picture */
static char *id3_picture(uint8_t *frame, uint32_t size, size_t *picture) {
    bool wide = size && (frame[0] == 1 || frame[0] == 2);
    uint32_t at = 1;
    while (at < size && frame[at]) at++;
    for (at += 2; at + 1 < size && (frame[at] || (wide && frame[at + 1]));) at += wide ? 2 : 1;
    at += wide ? 2 : 1;
    return at < size ? only_picture(frame, at, size - at, picture) : NULL;
}
static char *id3_cover(FILE *file, const uint8_t head[10], size_t *size) {
    uint8_t frame[10];
    long end = 10 + (long)sevens(head + 6);
    if (head[3] < 3 || head[5] & 64) return NULL;
    while (ftell(file) + 10 < end && fread(frame, 1, 10, file) == 10 && *frame) {
        uint32_t length = head[3] == 4 ? sevens(frame + 4) : big(frame + 4);
        if (length > INT32_MAX || (long)length > end - ftell(file)) return NULL;
        if (memcmp(frame, "APIC", 4)) {
            if (fseek(file, length, SEEK_CUR)) return NULL;
            continue;
        }
        uint8_t *all = malloc(length + 1);
        char *picture = all && fread(all, 1, length, file) == length ? id3_picture(all, length, size) : NULL;
        if (!picture) free(all);
        return picture;
    }
    return NULL;
}

char *tags_cover(int fd, size_t *size) {
    uint8_t head[10];
    FILE *file = fdopen(fd, "rb");
    char *picture = NULL;
    if (!file) { close(fd); return NULL; }
    if (fread(head, 1, 4, file) == 4) {
        if (!memcmp(head, "fLaC", 4)) picture = flac_cover(file, size);
        else if (!memcmp(head, "ID3", 3) && fread(head + 4, 1, 6, file) == 6) picture = id3_cover(file, head, size);
    }
    fclose(file);
    return picture;
}
