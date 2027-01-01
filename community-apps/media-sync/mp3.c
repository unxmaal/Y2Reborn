/* SPDX-License-Identifier: MIT */
#include "mp3.h"
#include <stdbool.h>
#include <string.h>

/* The frame at `h`: its bytes, and how long it plays; 0 when there is none. Layer 3 alone. */
static size_t frame(const unsigned char *h, double *ms) {
    static const short rates[2][16] = {{0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0},
                                       {0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0}};
    static const int samples[4] = {44100, 48000, 32000, 0};
    if (h[0] != 0xFF || (h[1] & 0xE6) != 0xE2) return 0;
    int version = h[1] >> 3 & 3;                 /* 3: MPEG 1, 2: MPEG 2, 0: MPEG 2.5 */
    int rate = rates[version != 3][h[2] >> 4], hertz = samples[h[2] >> 2 & 3];
    if (version == 1 || !rate || !hertz) return 0;
    hertz /= version == 3 ? 1 : version == 2 ? 2 : 4;
    int length = version == 3 ? 1152 : 576;
    *ms = length * 1000.0 / hertz;
    return (size_t)(length / 8 * rate * 1000 / hertz + (h[2] >> 1 & 1));
}
void mp3_take(mp3_length *m, const char *data, size_t size) {
    while (size) {
        if (m->skip) {
            size_t step = m->skip < size ? m->skip : size;
            data += step; size -= step; m->skip -= step;
            continue;
        }
        m->head[m->have++] = (unsigned char)*data++; size--;
        bool tag = !memcmp(m->head, "ID3", m->have < 3 ? m->have : 3);
        if (m->have < (tag ? 10 : 4)) continue;
        double ms = 0;
        size_t bytes = tag ? 10 + ((size_t)(m->head[6] & 127) << 21 | (size_t)(m->head[7] & 127) << 14
                                   | (size_t)(m->head[8] & 127) << 7 | (m->head[9] & 127)) : frame(m->head, &ms);
        if (bytes >= m->have) { m->skip = bytes - m->have; m->ms += ms; m->have = 0; }
        else memmove(m->head, m->head + 1, --m->have);       /* no frame here: look one further */
    }
}
