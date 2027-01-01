/* MD5 (RFC 1321). SPDX-License-Identifier: MIT */
#include "md5.h"
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

static void block(uint32_t state[4], const uint8_t *data) {
    static const uint8_t turns[4][4] = {{7, 12, 17, 22}, {5, 9, 14, 20}, {4, 11, 16, 23}, {6, 10, 15, 21}};
    uint32_t a = state[0], b = state[1], c = state[2], d = state[3], word[16];
    for (int i = 0; i < 16; i++, data += 4)
        word[i] = data[0] | (uint32_t)data[1] << 8 | (uint32_t)data[2] << 16 | (uint32_t)data[3] << 24;
    for (int i = 0; i < 64; i++) {
        uint32_t mixed;
        int from;
        if (i < 16) { mixed = (b & c) | (~b & d); from = i; }
        else if (i < 32) { mixed = (d & b) | (~d & c); from = (5 * i + 1) % 16; }
        else if (i < 48) { mixed = b ^ c ^ d; from = (3 * i + 5) % 16; }
        else { mixed = c ^ (b | ~d); from = 7 * i % 16; }
        mixed += a + (uint32_t)(int64_t)(fabs(sin(i + 1)) * 4294967296.0) + word[from];
        int turn = turns[i / 16][i % 4];
        a = d; d = c; c = b;
        b += mixed << turn | mixed >> (32 - turn);
    }
    state[0] += a; state[1] += b; state[2] += c; state[3] += d;
}
void md5(char digits[33], const char *const *parts) {
    uint32_t state[4] = {0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476};
    uint8_t held[64];
    uint64_t length = 0;
    for (; *parts; parts++)
        for (const char *at = *parts; *at; at++) {
            held[length++ % 64] = (uint8_t)*at;
            if (length % 64 == 0) block(state, held);
        }
    size_t used = length % 64;
    held[used++] = 0x80;
    if (used > 56) { memset(held + used, 0, 64 - used); block(state, held); used = 0; }
    memset(held + used, 0, 56 - used);
    for (int i = 0; i < 8; i++) held[56 + i] = (uint8_t)(length * 8 >> 8 * i);
    block(state, held);
    for (int i = 0; i < 16; i++) snprintf(digits + 2 * i, 3, "%02x", state[i / 4] >> 8 * (i % 4) & 255);
}
