/* MD5, which the Subsonic API asks for. Not for anything that has to be safe. SPDX-License-Identifier: MIT */
#ifndef MD5_H
#define MD5_H
/* The 32 hexadecimal digits of all `parts`, one after the other; the last one is NULL. */
void md5(char digits[33], const char *const *parts);
#endif
