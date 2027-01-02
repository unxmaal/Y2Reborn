/* Files in a ZIP archive, which an EPUB is. SPDX-License-Identifier: MIT */
#ifndef ZIP_H
#define ZIP_H
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef struct { char *name; uint32_t at, packed, size; uint16_t way, flags; } zip_file;
typedef struct { int fd; zip_file *files; int count; char *names; } zip;

bool zip_open(zip *, int fd);        /* `fd` stays the caller's */
void zip_close(zip *);
const zip_file *zip_find(const zip *, const char *name);
/* The file with a 0 after it, to free(); NULL when it is damaged, locked or larger than `most`. */
char *zip_read(const zip *, const zip_file *, size_t most, size_t *size);
#endif
