/* spanscope: execution profiling for C and C++.
 *
 * Link with libspanscope_c. Collection starts at the first recorded event and
 * the profile is written at normal exit, or by spanscope_flush(). Settings come
 * from SPANSCOPE_* environment variables; see the README next to this header.
 *
 * Define SPANSCOPE_DISABLED before including this header to compile every
 * SPANSCOPE_* macro to nothing, without evaluating its arguments. Caches then
 * answer every lookup with a miss, and the library is not needed.
 *
 * Every function is safe to call from any thread, but not from a signal
 * handler. In a child created by fork(), all of them do nothing.
 */
#ifndef SPANSCOPE_H
#define SPANSCOPE_H

#include <stddef.h>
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

/* One value that a function reads or writes. Build it with SPANSCOPE_DATA,
 * SPANSCOPE_VALUE or SPANSCOPE_RETURNED. */
typedef struct spanscope_data {
    const char *name; /* the same name on entry and at the end */
    const void *data;
    size_t len;
    int copy;         /* nonzero: the address says nothing, as for a copy */
} spanscope_data;

/* The fields of a tracked object at one moment. */
typedef struct spanscope_state spanscope_state;

/* Lists the fields of an object with spanscope_state_field(). It must return
 * normally: no longjmp() and no C++ exception. */
typedef void (*spanscope_describe)(const void *object, spanscope_state *state);

/* A cache for a pure function. Must have static storage duration; initialize it
 * with SPANSCOPE_CACHE. */
typedef struct spanscope_cache {
    const char *name;
    size_t value_size;  /* every value has this size */
    size_t max_entries; /* 0: no limit */
    int clear_on_full;  /* nonzero: empty a full cache; else keep it as it is */
    void *reserved;     /* initialize to NULL */
} spanscope_cache;

#define SPANSCOPE_CACHE(name, value_size, max_entries)                         \
    { name, value_size, max_entries, 0, 0 }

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
/* Says that this thread waited here for the work that attached the context. */
void spanscope_context_join(const spanscope_context *context);

/* The declarations below belong to the innermost call of this thread: make them
 * in the body of the function that opened the span. Without an open span they do
 * nothing. Declared bytes are read during the call of these functions and are not
 * kept, except where said. They must be initialized: declare the fields of a
 * struct one by one, because the padding between them has no value, and declare
 * what a pointer points to, not the pointer. */

/* Size of the input, for the growth of the time with it. */
void spanscope_size(uint64_t size);

/* Repeated arguments. Declare each argument at the start of the function, in the
 * same order in every call. To also compare results, call spanscope_probe_check()
 * there and spanscope_probe_return() before each return; a call that declares no
 * result counts as not compared. */
void spanscope_probe_arg(const void *data, size_t len);
void spanscope_probe_check(void);
void spanscope_probe_return(const void *data, size_t len);

/* Data and parallelism. Call spanscope_reads() once, before any call of another
 * measured function, with everything the function reads; call spanscope_writes()
 * once, at the end, with everything it leaves behind, also when that is nothing.
 * A call that leaves before spanscope_writes() is only partly known. */
void spanscope_reads(const spanscope_data *values, size_t count);
void spanscope_writes(const spanscope_data *values, size_t count);

/* Changes to an object: describe() lists its fields now and again at
 * spanscope_track_end(), which compares them. The object must stay alive and
 * readable until then; its fields may move, for example by realloc().
 * spanscope_track_end() may come only on the same thread, while the span is open.
 * A call that longjmp() leaves records nothing about its objects. */
spanscope_token spanscope_track_begin(const char *type_name,
                                      spanscope_describe describe,
                                      const void *object);
void spanscope_track_end(spanscope_token token);

#ifndef SPANSCOPE_DISABLED
/* Caches change what the program does, so they also work when profiling is off.
 * In a child created by fork() every lookup misses.
 *
 * Returns 1 and fills `value` with value_size bytes if the key was stored, else 0.
 * The key must hold everything the result depends on. */
int spanscope_cache_get(spanscope_cache *cache, const void *key, size_t key_len,
                        void *value);
/* Stores the result of a miss. The bytes are copied, so a value must not hold
 * pointers to memory that can be freed. */
void spanscope_cache_put(spanscope_cache *cache, const void *key, size_t key_len,
                         const void *value);

/* Only inside a describe function. The id keeps one object apart from another;
 * without it the address does. */
void spanscope_state_id(spanscope_state *state, uint64_t id);
void spanscope_state_field(spanscope_state *state, const char *name,
                           const void *data, size_t len);
#else
/* A describe function and a cache stay in the program, so these need stubs. */
static inline void spanscope_state_id(spanscope_state *state, uint64_t id) {
    (void)state, (void)id;
}
static inline void spanscope_state_field(spanscope_state *state,
                                         const char *name, const void *data,
                                         size_t len) {
    (void)state, (void)name, (void)data, (void)len;
}
static inline int spanscope_cache_get(spanscope_cache *cache, const void *key,
                                      size_t key_len, void *value) {
    (void)cache, (void)key, (void)key_len, (void)value;
    return 0;
}
static inline void spanscope_cache_put(spanscope_cache *cache, const void *key,
                                       size_t key_len, const void *value) {
    (void)cache, (void)key, (void)key_len, (void)value;
}
#endif

#ifdef __cplusplus
}
#endif

/* A value in memory that other calls can reach: the address counts. */
#define SPANSCOPE_DATA(name, data, len) {name, data, len, 0}
/* A value that the function has as a copy, such as a number passed by value. */
#define SPANSCOPE_VALUE(name, data, len) {name, data, len, 1}
/* What the function returns by value. */
#define SPANSCOPE_RETURNED(data, len) {"result", data, len, 1}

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
#define SPANSCOPE_SIZE(size) spanscope_size((uint64_t)(size))
#define SPANSCOPE_PROBE_ARG(data, len) spanscope_probe_arg((data), (len))
#define SPANSCOPE_PROBE_CHECK() spanscope_probe_check()
#define SPANSCOPE_PROBE_RETURN(data, len) spanscope_probe_return((data), (len))

/* SPANSCOPE_READS(SPANSCOPE_DATA("in", in, n), SPANSCOPE_VALUE("k", &k, sizeof k)); */
#define SPANSCOPE_READS(...)                                                   \
    do {                                                                       \
        const spanscope_data spanscope_values_[] = {__VA_ARGS__};              \
        spanscope_reads(spanscope_values_,                                     \
                        sizeof spanscope_values_ / sizeof *spanscope_values_); \
    } while (0)
#define SPANSCOPE_WRITES(...)                                                  \
    do {                                                                       \
        const spanscope_data spanscope_values_[] = {__VA_ARGS__};              \
        spanscope_writes(spanscope_values_,                                    \
                         sizeof spanscope_values_ / sizeof *spanscope_values_);\
    } while (0)
#define SPANSCOPE_WRITES_NOTHING() spanscope_writes(0, 0)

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

static inline __attribute__((unused, no_instrument_function)) void
spanscope_scope_track_end_(spanscope_token *token) {
    spanscope_track_end(*token);
}
/* Follows the changes to `*object` until the end of the enclosing block. Use it
 * after SPANSCOPE_SPAN; the object must live as long as that block. */
#define SPANSCOPE_TRACK(type_name, describe, object)                           \
    __attribute__((cleanup(spanscope_scope_track_end_), unused))               \
    spanscope_token SPANSCOPE_CONCAT(spanscope_track_, __LINE__) =             \
        spanscope_track_begin((type_name), (describe), (object))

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
/* Never evaluated, but keeps variables and functions used. */
#define SPANSCOPE_UNUSED_(x) (0 ? (void)(x) : (void)0)
#define SPANSCOPE_UNUSED2_(x, y) (0 ? ((void)(x), (void)(y)) : (void)0)
#define SPANSCOPE_SIZE(size) SPANSCOPE_UNUSED_(size)
#define SPANSCOPE_PROBE_ARG(data, len) SPANSCOPE_UNUSED2_(data, len)
#define SPANSCOPE_PROBE_CHECK() SPANSCOPE_NOTHING_
#define SPANSCOPE_PROBE_RETURN(data, len) SPANSCOPE_UNUSED2_(data, len)
#define SPANSCOPE_READS(...)                                                   \
    do {                                                                       \
        const spanscope_data spanscope_values_[] = {__VA_ARGS__};              \
        SPANSCOPE_UNUSED_(spanscope_values_);                                  \
    } while (0)
#define SPANSCOPE_WRITES(...) SPANSCOPE_READS(__VA_ARGS__)
#define SPANSCOPE_WRITES_NOTHING() SPANSCOPE_NOTHING_
#define SPANSCOPE_TRACK(type_name, describe, object)                           \
    SPANSCOPE_UNUSED2_(describe, object)
#define SPANSCOPE_SPAN(label) SPANSCOPE_NOTHING_
#define SPANSCOPE_ROOT(label) SPANSCOPE_NOTHING_
#define SPANSCOPE_ATTACH(context) SPANSCOPE_NOTHING_

#endif /* SPANSCOPE_DISABLED */

#ifdef __cplusplus
#include <string>
#include <type_traits>
#include <vector>

/* For numbers, enums, std::string and std::vector of numbers. They only take the
 * address and the size; other types need their fields declared one by one. */
namespace spanscope {

template <class T> struct is_plain {
    static const bool value =
        (std::is_arithmetic<T>::value || std::is_enum<T>::value) &&
        !std::is_same<typename std::remove_cv<T>::type, long double>::value;
};

/* Declares one argument of a probed function. */
template <class T> inline void probe_arg(const T &argument) {
    static_assert(is_plain<T>::value, "declare the fields one by one");
    SPANSCOPE_PROBE_ARG(&argument, sizeof argument);
}
inline void probe_arg(const std::string &argument) {
    SPANSCOPE_PROBE_ARG(argument.data(), argument.size());
}
template <class T> inline void probe_arg(const std::vector<T> &argument) {
    static_assert(is_plain<T>::value && !std::is_same<T, bool>::value,
                  "declare the elements one by one");
    SPANSCOPE_PROBE_ARG(argument.data(), argument.size() * sizeof(T));
}

/* Declares the result and returns it, after SPANSCOPE_PROBE_CHECK():
 * return spanscope::probe_return(total); */
template <class T> inline T probe_return(T result) {
    static_assert(is_plain<T>::value, "declare the fields one by one");
    SPANSCOPE_PROBE_RETURN(&result, sizeof result);
    return result;
}
inline std::string probe_return(std::string result) {
    SPANSCOPE_PROBE_RETURN(result.data(), result.size());
    return result;
}

/* The elements of a vector, for SPANSCOPE_READS and SPANSCOPE_WRITES. */
template <class T>
inline spanscope_data data(const char *name, const std::vector<T> &values) {
    static_assert(is_plain<T>::value && !std::is_same<T, bool>::value,
                  "declare the elements one by one");
    spanscope_data found = SPANSCOPE_DATA(name, values.data(),
                                          values.size() * sizeof(T));
    return found;
}

} // namespace spanscope
#endif

#endif /* SPANSCOPE_H */
