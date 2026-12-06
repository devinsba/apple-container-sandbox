/* Drives libsandbox from C: version, templates, config check, dry run, a real run + ls + stop, error path. */
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include "sandbox.h"

#define CHECK(c) do { if (!(c)) { fprintf(stderr, "FAIL line %d: %s (%s)\n", __LINE__, #c, sandbox_last_error() ? sandbox_last_error() : ""); exit(1); } } while (0)

static const char *cfg;
static void *runner(void *out) { *(int *)out = sandbox_run(cfg); return NULL; }

int main(int argc, char **argv) {
  cfg = argc > 1 ? argv[1] : "tests/c/sandbox.toml";
  printf("libsandbox %s\n", sandbox_version());

  char *templates = sandbox_template_list();
  CHECK(templates && strstr(templates, "paperclip"));
  sandbox_string_free(templates);

  CHECK(sandbox_config_check(cfg) == 0);
  char *plan = sandbox_dry_run(cfg);
  CHECK(plan && strstr(plan, "network create --internal --subnet 10."));
  sandbox_string_free(plan);

  CHECK(sandbox_stop("no-such-sandbox") == -1 && sandbox_last_error());
  CHECK(sandbox_config_check("/nonexistent.toml") == -1);
  CHECK(sandbox_run(NULL) == -1);

  pthread_t t; int code = 99;
  pthread_create(&t, NULL, runner, &code);
  int up = 0;
  for (int i = 0; i < 90 && !up; i++) {
    sleep(1);
    char *ls = sandbox_ls();
    up = ls && strstr(ls, "\"csmoke\"");
    if (up) printf("ls: %s\n", ls);
    sandbox_string_free(ls);
  }
  CHECK(up);
  CHECK(sandbox_stop("csmoke") == 0);
  pthread_join(t, NULL);
  printf("sandbox_run returned %d after stop\n", code);
  char *ls = sandbox_ls();
  CHECK(ls && !strstr(ls, "csmoke"));
  sandbox_string_free(ls);
  puts("c smoke OK");
  return 0;
}
