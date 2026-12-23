/* spanscope: execution profiling for C and C++.
 *
 * Link with libspanscope_c. Collection starts at the first recorded event and
 * the profile is written at normal exit, or by spanscope_flush(). Settings come
 * from SPANSCOPE_* environment variables; see the README next to this header.
 *
 * Define SPANSCOPE_DISABLED before including this header to compile every
 * SPANSCOPE_* macro to nothing, without evaluating its arguments.
 *
 * Every function is safe to call from any thread, but not from a signal
 * handler. In a child created by fork(), all of them do nothing.
 */
#ifndef SPANSCOPE_H
#define SPANSCOPE_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* One instrumented place in the source. Must have static storage duration;
 * the macros below declare it for you. */
typedef struct spanscope_site {
    const char *name;
    const char *file;
    uint32_t line;
    uint32_t root;   /* nonzero: each call is a run of its own in the report */
    void *reserved;  /* initialize to NULL */
} spanscope_site;

/* An open span or attachment on the calling thread. Zero when not recorded. */
typedef uint64_t spanscope_token;

/* Position in the call tree, to carry to another thread. */
typedef struct spanscope_context spanscope_context;

/* Starts collection and sets the output path; NULL keeps SPANSCOPE_OUTPUT or
 * its default, spanscope.json. Optional, but when a path is given it must come
 * before the first event. With -finstrument-functions main() itself is the
 * first event, so use SPANSCOPE_OUTPUT there. Returns 0, or -1 on error. */
int spanscope_init(const char *output);

/* Writes the profile now. Spans still open are not included. Returns 0, or -1
 * on error. */
int spanscope_flush(void);

/* Message of the last error on this thread, or "". Valid until the next call
 * of spanscope_init() or spanscope_flush() on this thread. */
const char *spanscope_last_error(void);

/* Opens a span. Close it with spanscope_exit() on the same thread. */
spanscope_token spanscope_enter(spanscope_site *site);

/* Closes a span or attachment. Those opened later and still open, for example
 * because longjmp() skipped their end, are closed too and count as cancelled. */
void spanscope_exit(spanscope_token token);

/* Annotate every open root call of this thread. The strings are copied. */
void spanscope_metric(const char *name, double value);
void spanscope_attribute(const char *name, const char *value);
void spanscope_outcome(const char *value);

/* Captures the current position in the call tree. Pass it to a thread, attach
 * it there, and release it once. One context can be attached many times. */
spanscope_context *spanscope_context_capture(void);
spanscope_token spanscope_context_attach(const spanscope_context *context);
void spanscope_context_release(spanscope_context *context);

#ifdef __cplusplus
}
#endif

#define SPANSCOPE_CONCAT_(a, b) a##b
#define SPANSCOPE_CONCAT(a, b) SPANSCOPE_CONCAT_(a, b)

#ifndef SPANSCOPE_DISABLED

#define SPANSCOPE_OPEN_(token, label, is_root)                                 \
    static spanscope_site SPANSCOPE_CONCAT(token, _site) = {                   \
        label, __FILE__, __LINE__, is_root, 0};                                \
    spanscope_token token = spanscope_enter(&SPANSCOPE_CONCAT(token, _site))

/* Explicit form for every compiler: SPANSCOPE_BEGIN(parse, "parse"); ...
 * SPANSCOPE_END(parse); */
#define SPANSCOPE_BEGIN(token, label) SPANSCOPE_OPEN_(token, label, 0)
#define SPANSCOPE_BEGIN_ROOT(token, label) SPANSCOPE_OPEN_(token, label, 1)
#define SPANSCOPE_END(token) spanscope_exit(token)

#define SPANSCOPE_METRIC(name, value) spanscope_metric((name), (double)(value))
#define SPANSCOPE_ATTRIBUTE(name, value) spanscope_attribute((name), (value))
#define SPANSCOPE_OUTCOME(value) spanscope_outcome((value))

#if defined(__GNUC__) || defined(__clang__)
static inline __attribute__((unused, no_instrument_function)) void
spanscope_scope_end_(spanscope_token *token) {
    spanscope_exit(*token);
}
#define SPANSCOPE_SCOPED_ __attribute__((cleanup(spanscope_scope_end_), unused))

#define SPANSCOPE_SCOPE_(token, label, is_root)                                \
    static spanscope_site SPANSCOPE_CONCAT(token, _site) = {                   \
        label, __FILE__, __LINE__, is_root, 0};                                \
    SPANSCOPE_SCOPED_ spanscope_token token =                                  \
        spanscope_enter(&SPANSCOPE_CONCAT(token, _site))

/* A span that lasts until the end of the enclosing block, however it is left.
 * The label must be a constant string; __func__ works too. */
#define SPANSCOPE_SPAN(label)                                                  \
    SPANSCOPE_SCOPE_(SPANSCOPE_CONCAT(spanscope_span_, __LINE__), label, 0)
/* Same, but each call is a run of its own, with metrics and attributes. */
#define SPANSCOPE_ROOT(label)                                                  \
    SPANSCOPE_SCOPE_(SPANSCOPE_CONCAT(spanscope_span_, __LINE__), label, 1)
/* Continues a captured context until the end of the enclosing block. */
#define SPANSCOPE_ATTACH(context)                                              \
    SPANSCOPE_SCOPED_ spanscope_token SPANSCOPE_CONCAT(                        \
        spanscope_attach_, __LINE__) = spanscope_context_attach(context)
#endif

#else /* SPANSCOPE_DISABLED */

#define SPANSCOPE_NOTHING_ ((void)0)
#define SPANSCOPE_BEGIN(token, label) SPANSCOPE_NOTHING_
#define SPANSCOPE_BEGIN_ROOT(token, label) SPANSCOPE_NOTHING_
#define SPANSCOPE_END(token) SPANSCOPE_NOTHING_
#define SPANSCOPE_METRIC(name, value) SPANSCOPE_NOTHING_
#define SPANSCOPE_ATTRIBUTE(name, value) SPANSCOPE_NOTHING_
#define SPANSCOPE_OUTCOME(value) SPANSCOPE_NOTHING_
#define SPANSCOPE_SPAN(label) SPANSCOPE_NOTHING_
#define SPANSCOPE_ROOT(label) SPANSCOPE_NOTHING_
#define SPANSCOPE_ATTACH(context) SPANSCOPE_NOTHING_

#endif /* SPANSCOPE_DISABLED */

#endif /* SPANSCOPE_H */
