/* Reads ZIP archives. Nothing in them is believed: every number is checked. SPDX-License-Identifier: MIT */
#include "zip.h"
#include "book.h"
#include <errno.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/stat.h>
#include <unistd.h>

#define INDEX_MAX (16u << 20)
enum { END = 22, ENTRY = 46, LOCAL = 30, COMMENT_MAX = 65535 };

static unsigned two(const unsigned char *b) { return b[0] | (unsigned)b[1] << 8; }
static uint32_t four(const unsigned char *b) { return two(b) | (uint32_t)two(b + 2) << 16; }
static bool read_at(int fd, void *to, size_t size, off_t at) {
    for (char *c = to; size;) {
        ssize_t n = pread(fd, c, size, at);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) return false;
        c += n; at += n; size -= (size_t)n;
    }
    return true;
}
static bool read_index(zip *z, const unsigned char *index, size_t size, unsigned count) {
    z->files = must(calloc(count + 1, sizeof(*z->files)));
    z->names = must(malloc(size + count + 1));
    char *name = z->names;
    for (size_t at = 0; count; count--) {
        const unsigned char *e = index + at;
        if (size - at < ENTRY || four(e) != 0x02014B50) return false;
        size_t length = two(e + 28), all = ENTRY + length + two(e + 30) + two(e + 32);
        if (size - at < all) return false;
        z->files[z->count++] = (zip_file){.name = name, .flags = (uint16_t)two(e + 8), .way = (uint16_t)two(e + 10), .packed = four(e + 20),
                                          .size = four(e + 24), .at = four(e + 42)};
        memcpy(name, e + ENTRY, length);
        name[length] = 0;
        name += length + 1;
        at += all;
    }
    return z->count > 0;
}
bool zip_open(zip *z, int fd) {
    struct stat found;
    *z = (zip){.fd = fd};
    if (fstat(fd, &found) || found.st_size < END) return false;
    size_t tail = found.st_size < END + COMMENT_MAX ? (size_t)found.st_size : END + COMMENT_MAX;
    unsigned char *last = must(malloc(tail)), *index = NULL;
    bool good = false;
    if (read_at(fd, last, tail, found.st_size - (off_t)tail)) {
        for (size_t at = tail - END + 1; at-- > 0 && !index;) {
            if (four(last + at) != 0x06054B50) continue;
            uint32_t size = four(last + at + 12), from = four(last + at + 16);
            if (size > INDEX_MAX || (off_t)from + (off_t)size > found.st_size) break;
            index = must(malloc(size + 1));
            good = read_at(fd, index, size, from) && read_index(z, index, size, two(last + at + 10));
        }
    }
    free(last);
    free(index);
    if (!good) zip_close(z);
    return good;
}
void zip_close(zip *z) {
    free(z->files);
    free(z->names);
    *z = (zip){.fd = -1};
}
const zip_file *zip_find(const zip *z, const char *name) {
    for (int i = 0; i < z->count; i++) if (!strcmp(z->files[i].name, name)) return &z->files[i];
    for (int i = 0; i < z->count; i++) if (!strcasecmp(z->files[i].name, name)) return &z->files[i];   /* made on Windows */
    return NULL;
}
char *zip_read(const zip *z, const zip_file *f, size_t most, size_t *size) {
    unsigned char head[LOCAL];
    if (!f || f->size > most || f->packed > most || (f->flags & 1) || (f->way != 0 && f->way != 8) || (!f->way && f->packed != f->size)) return NULL;
    if (!read_at(z->fd, head, LOCAL, f->at) || four(head) != 0x04034B50) return NULL;
    char *packed = must(malloc((size_t)f->packed + 1)), *data = NULL;
    if (read_at(z->fd, packed, f->packed, (off_t)f->at + LOCAL + (off_t)two(head + 26) + (off_t)two(head + 28))) {
        if (!f->way) { data = packed; packed = NULL; }
        else {
            data = must(malloc((size_t)f->size + 1));
            if (inflate_raw(packed, f->packed, data, f->size) != (int)f->size) { free(data); data = NULL; }
        }
    }
    free(packed);
    if (data) data[f->size] = 0;
    if (size) *size = f->size;
    return data;
}
