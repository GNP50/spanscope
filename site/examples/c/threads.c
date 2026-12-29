#include <pthread.h>
#include <unistd.h>
#include "spanscope.h"

static void *download(void *argument) {
    SPANSCOPE_ATTACH((spanscope_context *)argument);
    SPANSCOPE_SPAN("download");
    usleep(5000);
    return NULL;
}

static void run(void) {
    SPANSCOPE_ROOT("run");
    pthread_t threads[3];
    spanscope_context *context = spanscope_context_capture();
    for (int page = 0; page < 3; page++)
        pthread_create(&threads[page], NULL, download, context);
    for (int page = 0; page < 3; page++) pthread_join(threads[page], NULL);
    spanscope_context_release(context);
}

int main(void) {
    run();
    return 0;
}
