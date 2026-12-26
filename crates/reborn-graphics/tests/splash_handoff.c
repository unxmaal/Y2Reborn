/* The player's side of the splash handoff, against a real UNIX socket. */
#define _POSIX_C_SOURCE 200809L
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>
static double now(void) {
  struct timespec t;
  clock_gettime(CLOCK_MONOTONIC, &t);
  return t.tv_sec + t.tv_nsec / 1e9;
}
#include "../native/splash-handoff.h"

static int failures;
#define CHECK(x)                                                              \
  do {                                                                        \
    if (!(x)) {                                                               \
      fprintf(stderr, "%s:%d: %s\n", __FILE__, __LINE__, #x);                 \
      failures++;                                                             \
    }                                                                         \
  } while (0)

struct server {
  int listener;
  const char *reply;
  bool hang_up;
  char request[64], after[64];
  size_t request_length, after_length;
  int descriptors, received;
};

static void *serve(void *argument) {
  struct server *s = argument;
  int peer = accept(s->listener, NULL, NULL);
  if (peer < 0) abort();
  /* A client that leaves its socket open must fail the test, not hang it. */
  struct timeval patience = {.tv_sec = 5};
  setsockopt(peer, SOL_SOCKET, SO_RCVTIMEO, &patience, sizeof(patience));
  union { struct cmsghdr align; char bytes[CMSG_SPACE(4 * sizeof(int))]; } control;
  struct iovec part = {.iov_base = s->request, .iov_len = sizeof(s->request)};
  struct msghdr message = {.msg_iov = &part, .msg_iovlen = 1,
                           .msg_control = control.bytes,
                           .msg_controllen = sizeof(control.bytes)};
  ssize_t n = recvmsg(peer, &message, 0);
  s->request_length = n > 0 ? (size_t)n : 0;
  for (struct cmsghdr *c = CMSG_FIRSTHDR(&message); c; c = CMSG_NXTHDR(&message, c)) {
    if (c->cmsg_level != SOL_SOCKET || c->cmsg_type != SCM_RIGHTS) continue;
    for (size_t i = 0; i < (c->cmsg_len - CMSG_LEN(0)) / sizeof(int); i++) {
      int fd;
      memcpy(&fd, CMSG_DATA(c) + i * sizeof(int), sizeof(int));
      if (s->descriptors++) close(fd);
      else s->received = fd;
    }
  }
  size_t length = strlen(s->reply);
  if (length && send(peer, s->reply, length, MSG_NOSIGNAL) != (ssize_t)length) abort();
  if (!s->hang_up)
    while (s->after_length < sizeof(s->after) &&
           (n = recv(peer, s->after + s->after_length,
                     sizeof(s->after) - s->after_length, 0)) > 0)
      s->after_length += (size_t)n;
  close(peer);
  return NULL;
}

static char path[100];
static pthread_t thread;

static void start(struct server *s, const char *reply, bool hang_up) {
  *s = (struct server){.reply = reply, .hang_up = hang_up, .received = -1};
  struct sockaddr_un address = {.sun_family = AF_UNIX};
  strcpy(address.sun_path, path);
  unlink(path);
  s->listener = socket(AF_UNIX, SOCK_STREAM, 0);
  if (s->listener < 0 ||
      bind(s->listener, (struct sockaddr *)&address, sizeof(address)) ||
      listen(s->listener, 1) || pthread_create(&thread, NULL, serve, s))
    abort();
}
/* Call only once the client's socket is closed. */
static void finish(struct server *s) {
  if (pthread_join(thread, NULL)) abort();
  close(s->listener);
  if (s->received >= 0) close(s->received);
}

static int open_descriptors(void) {
  DIR *d = opendir("/proc/self/fd");
  if (!d) abort();
  int count = 0;
  while (readdir(d)) count++;
  closedir(d);
  return count;
}

static bool is_ready(const struct server *s) {
  return s->request_length == 8 && !memcmp(s->request, "READY 1\n", 8);
}

int main(int argc, char **argv) {
  if (argc != 2 || snprintf(path, sizeof(path), "%s/s", argv[1]) >= (int)sizeof(path))
    return 2;
  char card_path[120];
  snprintf(card_path, sizeof(card_path), "%s/card", argv[1]);
  int card = open(card_path, O_RDWR | O_CREAT, 0600);
  if (card < 0) return 2;
  struct stat card_stat, received_stat;
  if (fstat(card, &card_stat)) return 2;
  int before = open_descriptors();
  struct server s;
  bool handed;

  handed = true;
  CHECK(rb_splash_begin_card(path, card, &handed) == -1 && !handed);
  CHECK(open_descriptors() == before);

  /* A free display, with and without a card. */
  start(&s, "RELEASED 1\n", false);
  handed = true;
  int fd = rb_splash_begin_card(path, card, &handed);
  CHECK(fd >= 0 && !handed);
  rb_splash_presented(fd);
  finish(&s);
  CHECK(is_ready(&s));
  CHECK(s.after_length == 12 && !memcmp(s.after, "PRESENTED 1\n", 12));

  start(&s, "RELEASED 1\n", false);
  fd = rb_splash_begin(path);
  CHECK(fd >= 0);
  rb_splash_presented(fd);
  finish(&s);
  CHECK(is_ready(&s) && s.descriptors == 0);
  CHECK(open_descriptors() == before);

  static const struct { const char *reply; bool hang_up; int error; } bad[] = {
      {"RELEASED 0\n", false, EPROTO}, {"RELEASED 3\n", false, EPROTO},
      {"RELEASED 2 ", false, EPROTO},  {"released 1\n", false, EPROTO},
      {"RELEA", false, ETIMEDOUT},     {"RELEA", true, EPROTO},
      {"", true, EPROTO}};
  for (size_t i = 0; i < sizeof(bad) / sizeof(bad[0]); i++) {
    start(&s, bad[i].reply, bad[i].hang_up);
    handed = true;
    fd = rb_splash_begin_card(path, card, &handed);
    CHECK(fd == -bad[i].error - 1 && !handed);
    if (fd >= 0) close(fd);
    finish(&s);
    CHECK(open_descriptors() == before);
    CHECK(fcntl(card, F_GETFD) >= 0);
  }

  /* The card goes with READY. */
  start(&s, "RELEASED 1\n", false);
  fd = rb_splash_begin_card(path, card, &handed);
  if (fd >= 0) close(fd);
  CHECK(pthread_join(thread, NULL) == 0);
  CHECK(is_ready(&s) && s.descriptors == 1);
  CHECK(s.received >= 0 && !fstat(s.received, &received_stat) &&
        received_stat.st_dev == card_stat.st_dev &&
        received_stat.st_ino == card_stat.st_ino);
  close(s.listener);
  if (s.received >= 0) close(s.received);

  /* A display handed over. */
  start(&s, "RELEASED 2\n", false);
  handed = false;
  fd = rb_splash_begin_card(path, card, &handed);
  CHECK(fd >= 0 && handed);
  rb_splash_presented(fd);
  finish(&s);
  CHECK(open_descriptors() == before);

  close(card);
  return failures ? 1 : 0;
}
