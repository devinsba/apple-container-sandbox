/* libsandbox: the sandbox CLI as a C library. Link with -lsandbox (libsandbox.dylib / libsandbox.a).
 *
 * int functions: 0 on success, -1 on failure (sandbox_run: the guest's exit code, -1 on failure).
 * char* functions: NULL on failure; otherwise free with sandbox_string_free().
 * After a failure, sandbox_last_error() describes it (thread-local; valid until the next failing call). */
#ifndef SANDBOX_H
#define SANDBOX_H
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif

const char *sandbox_last_error(void);
const char *sandbox_version(void);
void sandbox_string_free(char *s);

int   sandbox_run(const char *config_path);          /* blocks until the sandbox exits */
char *sandbox_dry_run(const char *config_path);      /* `container` commands it would run */
int   sandbox_config_check(const char *config_path);
char *sandbox_ls(void);                              /* JSON array of running sandboxes */
int   sandbox_stop(const char *name);
char *sandbox_log_tail(const char *name, unsigned lines);
char *sandbox_template_list(void);                        /* "name\timage\n" lines */
int   sandbox_template_build(const char *name);           /* template name or "all" */
int   sandbox_gateway_serve(uint16_t port);          /* blocks */
int   sandbox_gateway_install(void);                 /* launchd service + /etc/resolver */
int   sandbox_gateway_uninstall(void);

#ifdef __cplusplus
}
#endif
#endif
