/* The cover in the tags of a song file: FLAC and MP3. SPDX-License-Identifier: MIT */
#ifndef TAGS_H
#define TAGS_H
#include <stddef.h>

/* A JPEG or PNG file to free(), or NULL. Closes `fd`. */
char *tags_cover(int fd, size_t *size);
#endif
