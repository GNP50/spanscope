package io.github.gnp50.spanscope;

import java.util.Collection;
import java.util.List;
import java.util.concurrent.AbstractExecutorService;
import java.util.concurrent.Callable;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Future;
import java.util.concurrent.FutureTask;
import java.util.concurrent.RunnableFuture;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;

/** Connects each task with the call that submits it. */
final class TracedExecutor extends AbstractExecutorService {
    private final ExecutorService inner;

    TracedExecutor(ExecutorService inner) {
        this.inner = inner;
    }

    private static final class Task<T> extends FutureTask<T> {
        private final Handoff handoff;

        Task(Handoff handoff, Callable<T> work) {
            super(handoff.wrap(work));
            this.handoff = handoff;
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
            if (isDone() && !isCancelled()) {
                handoff.join();
            }
        }
    }

    @Override
    protected <T> RunnableFuture<T> newTaskFor(Callable<T> work) {
        return new Task<>(Spanscope.propagate(), work);
    }

    @Override
    protected <T> RunnableFuture<T> newTaskFor(Runnable work, T value) {
        return newTaskFor(() -> {
            work.run();
            return value;
        });
    }

    @Override
    public <T> List<Future<T>> invokeAll(Collection<? extends Callable<T>> all) throws InterruptedException {
        return joined(super.invokeAll(all));
    }

    @Override
    public <T> List<Future<T>> invokeAll(Collection<? extends Callable<T>> all, long time, TimeUnit unit)
            throws InterruptedException {
        return joined(super.invokeAll(all, time, unit));
    }

    /** The other class waits only for those that are not done yet. */
    private static <T> List<Future<T>> joined(List<Future<T>> all) {
        for (Future<T> one : all) {
            ((Task<T>) one).joined();
        }
        return all;
    }

    @Override
    public void execute(Runnable work) {
        if (work instanceof Task) {
            inner.execute(work);
            return;
        }
        Handoff handoff = Spanscope.propagate();
        inner.execute(() -> {
            try {
                handoff.wrap(work).run();
            } finally {
                handoff.release();
            }
        });
    }

    @Override
    public void shutdown() {
        inner.shutdown();
    }

    @Override
    public List<Runnable> shutdownNow() {
        return inner.shutdownNow();
    }

    @Override
    public boolean isShutdown() {
        return inner.isShutdown();
    }

    @Override
    public boolean isTerminated() {
        return inner.isTerminated();
    }

    @Override
    public boolean awaitTermination(long time, TimeUnit unit) throws InterruptedException {
        return inner.awaitTermination(time, unit);
    }
}
