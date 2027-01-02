/* Packed data and pictures, both read by the SDK's stb_image.h (public domain): it has the unpacker that PNG and ZIP share, and
 * it reads GIF, which y2_picture() doesn't. SPDX-License-Identifier: MIT */
#include "book.h"
#include <limits.h>
#include <stdlib.h>

#define STB_IMAGE_IMPLEMENTATION
#define STB_IMAGE_STATIC
#define STBI_ONLY_PNG
#define STBI_ONLY_JPEG
#define STBI_ONLY_GIF
#define STBI_NO_STDIO
#define STBI_NO_HDR
#define STBI_NO_LINEAR
#define STBI_MAX_DIMENSIONS 8192
#ifdef __ARM_NEON
#define STBI_NEON
#endif
#pragma GCC diagnostic ignored "-Wunused-function"   /* to the end of the file: GCC tells it there */
#include "stb_image.h"

#define PIXELS_MAX (16 << 20)        /* 64 MB while it is read */

int inflate_raw(const char *from, size_t size, char *to, size_t room) {
    if (size > INT_MAX || room > INT_MAX) return -1;
    return stbi_zlib_decode_noheader_buffer(to, (int)room, from, (int)size);
}
bool picture_size(const char *data, size_t size, int *w, int *h) {
    int parts;
    return size <= INT_MAX && stbi_info_from_memory((const unsigned char *)data, (int)size, w, h, &parts) && *w > 0 && *h > 0
        && *w <= PIXELS_MAX / *h;
}
uint32_t *picture_fitted(const char *data, size_t size, int w, int h, bool crop) {
    int have_w, have_h, parts;
    if (!picture_size(data, size, &have_w, &have_h)) return NULL;
    unsigned char *bytes = stbi_load_from_memory((const unsigned char *)data, (int)size, &have_w, &have_h, &parts, 4);
    if (!bytes) return NULL;
    /* Drawings are often black on nothing, which a dark page would swallow. */
    uint32_t *pixels = (uint32_t *)(void *)bytes;
    for (size_t i = 0, count = (size_t)have_w * (size_t)have_h; i < count; i++) {
        const unsigned char *b = bytes + 4 * i;
        unsigned a = b[3], r = (b[0] * a + 255 * (255 - a)) / 255, g = (b[1] * a + 255 * (255 - a)) / 255, l = (b[2] * a + 255 * (255 - a)) / 255;
        pixels[i] = 0xFF000000u | r << 16 | g << 8 | l;
    }
    if (crop) {                      /* the top of what is too tall for w x h */
        int tall = (int)((int64_t)have_w * h / w);
        if (tall > 0 && tall < have_h) have_h = tall;
    }
    uint32_t *out = y2_resize(pixels, have_w, have_h, w, h);
    free(bytes);
    return out;
}
