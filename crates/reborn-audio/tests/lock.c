/* The activity lock, on real files in a folder of the test's own. */
#include "../native/audio.c"

#include <dirent.h>
#include <sys/stat.h>

static int failures;
#define CHECK(x)                                                              \
  do {                                                                        \
    if (!(x)) {                                                               \
      fprintf(stderr, "%s:%d: %s\n", __FILE__, __LINE__, #x);                 \
      failures++;                                                             \
    }                                                                         \
  } while (0)

static int open_descriptors(void) {
  DIR *d = opendir("/proc/self/fd");
  if (!d)
    abort();
  int count = 0;
  while (readdir(d))
    count++;
  closedir(d);
  return count;
}

static void make(const char *path, mode_t mode) {
  int fd = open(path, O_WRONLY | O_CREAT | O_EXCL, 0600);
  if (fd < 0 || fchmod(fd, mode) || close(fd))
    abort();
}

/* Another holder is let in only if it asks to share. */
static void check_held_shared(const char *path) {
  int other = open(path, O_RDONLY);
  CHECK(other >= 0);
  CHECK(flock(other, LOCK_EX | LOCK_NB) == -1 && errno == EWOULDBLOCK);
  CHECK(flock(other, LOCK_SH | LOCK_NB) == 0);
  close(other);
}

int main(int argc, char **argv) {
  char path[256], target[256];
  if (argc != 3 ||
      snprintf(path, sizeof(path), "%s/lock", argv[1]) >= (int)sizeof(path) ||
      snprintf(target, sizeof(target), "%s/target", argv[1]) >= (int)sizeof(target))
    return 2;
  alarm(10); /* nothing here may wait */
  umask(022);
  int before = open_descriptors();

  if (!strcmp(argv[2], "read-only")) {
    if (!geteuid()) {
      fprintf(stderr, "run as root: a lock that may only be read proves nothing\n");
      return 0;
    }
    make(path, 0400);
    int fd = activity_lock(path);
    CHECK(fd >= 0);
    if (fd >= 0) {
      CHECK(fcntl(fd, F_GETFD) & FD_CLOEXEC);
      check_held_shared(path);
      close(fd);
    }
  } else if (!strcmp(argv[2], "link")) {
    make(target, 0600);
    if (symlink(target, path))
      abort();
    int fd = activity_lock(path);
    CHECK(fd == -ELOOP);
    if (fd >= 0)
      close(fd);
  } else if (!strcmp(argv[2], "busy")) {
    make(path, 0600);
    int sleeper = open(path, O_RDWR);
    if (sleeper < 0 || flock(sleeper, LOCK_EX | LOCK_NB))
      abort();
    int held = open_descriptors();
    int fd = activity_lock(path);
    CHECK(fd == -EWOULDBLOCK);
    CHECK(open_descriptors() == held);
    if (fd >= 0)
      close(fd);
    close(sleeper);
  } else if (!strcmp(argv[2], "missing")) {
    int fd = activity_lock(path);
    CHECK(fd >= 0);
    if (fd >= 0) {
      struct stat made;
      CHECK(!stat(path, &made) && S_ISREG(made.st_mode) &&
            (made.st_mode & 07777) == 0600);
      CHECK((fcntl(fd, F_GETFL) & O_ACCMODE) == O_RDWR);
      CHECK(fcntl(fd, F_GETFD) & FD_CLOEXEC);
      check_held_shared(path);
      close(fd);
    }
  } else {
    return 2;
  }
  CHECK(open_descriptors() == before);
  return failures ? 1 : 0;
}
