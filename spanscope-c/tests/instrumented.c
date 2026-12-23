/* Compiled with -finstrument-functions and no spanscope code. */
#include <pthread.h>
#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

static jmp_buf recovery;
static volatile unsigned sink;

__attribute__((noinline)) static void leaf(void) { sink++; }

__attribute__((noinline)) static void repeated(void) {
    for (int i = 0; i < 1000; i++) leaf();
}

__attribute__((noinline)) static void fails(void) {
    leaf();
    longjmp(recovery, 1);
}

__attribute__((noinline)) static void guarded(void) {
    if (setjmp(recovery) == 0) fails();
    leaf();
}

__attribute__((noinline)) static void recursive(int depth) {
    if (depth > 0) recursive(depth - 1);
    sink++;
}

__attribute__((noinline)) static void *thread_main(void *unused) {
    leaf();
    return unused;
}

__attribute__((noinline)) static void leave(void) { exit(0); }

int main(int argc, char **argv) {
    if (argc > 1 && !strcmp(argv[1], "fork")) {
        pid_t child = fork();
        if (child == 0) {
            repeated();
            exit(0); /* runs exit hooks in the child */
        }
        int status = -1;
        waitpid(child, &status, 0);
        /* The parent has not exited, so there must be no profile yet. */
        return status != 0 || access(argv[2], F_OK) == 0;
    }
    pthread_t thread;
    repeated();
    guarded();
    recursive(3);
    if (pthread_create(&thread, NULL, thread_main, NULL) != 0) return 1;
    pthread_join(thread, NULL);
    leave();
}
