/* Plain text and Markdown as chapters. SPDX-License-Identifier: MIT */
#ifndef PLAIN_H
#define PLAIN_H
#include "book.h"
void read_plain(chapter *, const char *data, size_t size);
void read_markdown(chapter *, const char *data, size_t size, const char *base);      /* `base`: its name, for pictures */
#endif
