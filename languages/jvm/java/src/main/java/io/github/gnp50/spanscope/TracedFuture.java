package io.github.gnp50.spanscope;

import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.Executor;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import java.util.function.Supplier;

/** Knows who waits for it. */
final class TracedFuture<T> extends CompletableFuture<T> {
    private final Handoff handoff = Spanscope.propagate();

    static <T> CompletableFuture<T> start(Supplier<T> work, Executor executor) {
        TracedFuture<T> future = new TracedFuture<>();
        executor.execute(() -> {
            T result = null;
            Throwable failure = null;
            Handoff.Attached attached = future.handoff.attach();
            try {
                result = work.get();
            } catch (Throwable error) {
                failure = error;
            } finally {
                attached.close();
            }
            if (failure == null) {
                future.complete(result);
            } else {
                future.completeExceptionally(failure);
            }
        });
        return future;
    }

    @Override
    public <U> CompletableFuture<U> newIncompleteFuture() {
        return new CompletableFuture<>();
    }

    @Override
    public T join() {
        try {
            return super.join();
        } finally {
            handoff.join();
        }
    }

    @Override
    public T get() throws InterruptedException, ExecutionException {
        try {
            return super.get();
        } finally {
            joined();
        }
    }

    @Override
    public T get(long time, TimeUnit unit) throws InterruptedException, ExecutionException, TimeoutException {
        try {
            return super.get(time, unit);
        } finally {
            joined();
        }
    }

    private void joined() {
        if (isDone()) {
            handoff.join();
        }
    }
}
