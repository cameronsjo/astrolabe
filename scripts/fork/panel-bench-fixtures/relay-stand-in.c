// FORK(panel-bench): a stand-in for the Astrolabe relay's session.sock, so the Chat pane has a
// long session to draw and a stream to follow. Built by scripts/fork/panel-bench on a throwaway
// CI machine only. A compiled program because on macOS the app checks that the listener is the
// account's own ~/.local/bin/astrolabe-relay, which a script never is.
//
//   astrolabe-relay <session.sock> <seed.ndjson> <live.ndjson> <flag file> <events per second>
//
// Each connection: answers the hello, sends the seed file once the app subscribes, then one line
// of the live file at a time while the flag file exists. It reads nothing else and answers no
// approval.
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <unistd.h>

static int send_all(int fd, const char *p, size_t n) {
  while (n > 0) {
    ssize_t w = write(fd, p, n);
    if (w <= 0) return -1;
    p += w;
    n -= (size_t)w;
  }
  return 0;
}

static int read_line(int fd, char *buf, size_t max) {
  size_t n = 0;
  char c;
  while (read(fd, &c, 1) == 1) {
    if (c == '\n') { buf[n] = 0; return 1; }
    if (n + 1 < max) buf[n++] = c;
  }
  return 0;
}

static void serve(int fd, char **argv) {
  static const char hello[] = "{\"frame\":\"hello\",\"protocol\":1,\"min_client\":0,\"relay_version\":\"stand-in\",\"features\":[]}\n";
  char req[65536];
  if (!read_line(fd, req, sizeof req) || send_all(fd, hello, sizeof hello - 1)) return;
  do { if (!read_line(fd, req, sizeof req)) return; } while (!strstr(req, "\"subscribe\""));
  char *line = NULL;
  size_t cap = 0;
  ssize_t n;
  FILE *seed = fopen(argv[2], "r");
  if (!seed) return;
  while ((n = getline(&line, &cap, seed)) > 0) if (send_all(fd, line, (size_t)n)) return;
  fclose(seed);
  FILE *live = fopen(argv[3], "r");
  if (!live) return;
  int rate = atoi(argv[5]);
  if (rate < 1) rate = 1;
  for (;;) {
    if (access(argv[4], F_OK) == 0) {
      if ((n = getline(&line, &cap, live)) <= 0) break;
      if (send_all(fd, line, (size_t)n)) return;
    }
    usleep((useconds_t)(1000000 / rate));
  }
  while (read_line(fd, req, sizeof req)) {}
}

int main(int argc, char **argv) {
  if (argc != 6) return 0;  // The app may start "the relay" itself, with no arguments.
  signal(SIGCHLD, SIG_IGN);
  signal(SIGPIPE, SIG_IGN);
  struct sockaddr_un at = {.sun_family = AF_UNIX};
  if (strlen(argv[1]) >= sizeof at.sun_path) { fprintf(stderr, "socket path too long\n"); return 1; }
  strcpy(at.sun_path, argv[1]);
  umask(0177);  // the socket is the account's own from the moment it exists
  int s = socket(AF_UNIX, SOCK_STREAM, 0);
  if (s < 0 || bind(s, (struct sockaddr *)&at, sizeof at) || chmod(argv[1], 0600) || listen(s, 8)) { perror("session.sock"); return 1; }
  for (;;) {
    int c = accept(s, NULL, NULL);
    if (c < 0) continue;
    if (fork() == 0) { close(s); serve(c, argv); close(c); _exit(0); }
    close(c);
  }
}
