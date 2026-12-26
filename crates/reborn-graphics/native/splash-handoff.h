/* SPDX-License-Identifier: MIT
 * Bounded local display handoff. The caller already owns its DRM fd and has
 * rendered a first backbuffer before READY. The splash keeps its FB alive until
 * PRESENTED, so releasing master never exposes fbcon or freed scanout memory. */
#include <stdbool.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <sys/time.h>

static inline int rb_splash_begin_card(const char *path, int card, bool *handed) {
  *handed = false;
  int fd = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
  if (fd < 0) return -errno - 1;
  struct sockaddr_un address = {.sun_family = AF_UNIX};
  if (strlen(path) >= sizeof(address.sun_path)) { close(fd); return -EINVAL - 1; }
  strcpy(address.sun_path, path);
  struct timeval timeout = {.tv_sec = 2};
  setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &timeout, sizeof(timeout));
  setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &timeout, sizeof(timeout));
  if (connect(fd, (struct sockaddr *)&address, sizeof(address))) {
    int error = errno; close(fd);
    return error == ENOENT || error == ECONNREFUSED ? -1 : -error - 1;
  }
  /* The card travels with the first bytes of the request. */
  char request[] = "READY 1\n";
  struct iovec part = {.iov_base = request, .iov_len = 8};
  union { struct cmsghdr align; char bytes[CMSG_SPACE(sizeof(int))]; } control;
  struct msghdr message = {.msg_iov = &part, .msg_iovlen = 1};
  if (card >= 0) {
    memset(&control, 0, sizeof(control));
    message.msg_control = control.bytes;
    message.msg_controllen = sizeof(control.bytes);
    struct cmsghdr *header = CMSG_FIRSTHDR(&message);
    header->cmsg_level = SOL_SOCKET;
    header->cmsg_type = SCM_RIGHTS;
    header->cmsg_len = CMSG_LEN(sizeof(int));
    memcpy(CMSG_DATA(header), &card, sizeof(int));
  }
  for (size_t done = 0; done < 8;) {
    ssize_t n = done ? send(fd, request + done, 8 - done, MSG_NOSIGNAL)
                     : sendmsg(fd, &message, MSG_NOSIGNAL);
    if (n < 0 && errno == EINTR) continue;
    if (n <= 0) { close(fd); return -EIO - 1; }
    done += (size_t)n;
  }
  char reply[11]; size_t used = 0;
  /* Absolute deadline, so a peer cannot extend this by trickling bytes. */
  double deadline = now() + 2;
  while (used < sizeof(reply)) {
    struct pollfd p = {.fd = fd, .events = POLLIN};
    int ms = (int)((deadline - now()) * 1000);
    if (ms <= 0 || poll(&p, 1, ms) <= 0) { close(fd); return -ETIMEDOUT - 1; }
    ssize_t n = recv(fd, reply + used, sizeof(reply) - used, 0);
    if (n <= 0) { close(fd); return -EPROTO - 1; }
    used += (size_t)n;
  }
  *handed = !memcmp(reply, "RELEASED 2\n", sizeof(reply));
  if (!*handed && memcmp(reply, "RELEASED 1\n", sizeof(reply))) {
    close(fd); return -EPROTO - 1;
  }
  return fd;
}
static inline int rb_splash_begin(const char *path) {
  bool handed;
  return rb_splash_begin_card(path, -1, &handed);
}
static inline void rb_splash_presented(int fd) {
  if (fd >= 0) { (void)send(fd, "PRESENTED 1\n", 12, MSG_NOSIGNAL); close(fd); }
}
