package io.github.gnp50.spanscope;

import io.github.gnp50.spanscope.internal.Fork;
import java.util.concurrent.Callable;

/**
 * Connects work on another thread with the call that asked for it. {@link Spanscope#executor}
 * does this for you.
 *
 * <pre>{@code
 * var handoff = Spanscope.propagate();          // the caller
 * queue.put(new Job(handoff, rows));
 * job.await();
 * handoff.join();
 *
 * try (var work = job.handoff.attach()) { ... } // the worker, before it tells the caller
 * }</pre>
 */
public final class Handoff {
    private final Fork fork = Fork.begin();

    Handoff() {}

    /** The work on this thread belongs to the caller until {@link Attached#close}. */
    public Attached attach() {
        if (fork == null) {
            return () -> { };
        }
        Fork.Attachment attachment = fork.attach();
        return () -> fork.detach(attachment);
    }

    /** Work that runs attached, to give to a thread. */
    public Runnable wrap(Runnable work) {
        return () -> {
            Attached attached = attach();
            try {
                work.run();
            } finally {
                attached.close();
            }
        };
    }

    /** Work that runs attached, to give to an executor. */
    public <T> Callable<T> wrap(Callable<T> work) {
        return () -> {
            Attached attached = attach();
            try {
                return work.call();
            } finally {
                attached.close();
            }
        };
    }

    /** The caller has waited for all of the work. */
    public void join() {
        if (fork != null) {
            fork.join();
        }
    }

    void release() {
        if (fork != null) {
            fork.release();
        }
    }

    /** Work that runs. */
    @FunctionalInterface
    public interface Attached extends AutoCloseable {
        /** Ends the work. Do it before you tell anybody. */
        @Override
        void close();
    }
}
