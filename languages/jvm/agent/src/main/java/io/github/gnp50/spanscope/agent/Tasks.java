package io.github.gnp50.spanscope.agent;

import io.github.gnp50.spanscope.internal.Fork;
import java.util.Set;
import java.util.concurrent.Callable;
import java.util.function.Supplier;
import org.objectweb.asm.Opcodes;
import org.objectweb.asm.commons.GeneratorAdapter;

/** In programs without marks, connects the work given to other threads with its caller. */
public final class Tasks {
    private Tasks() {}

    private static final Set<String> METHODS = Set.of("execute", "submit", "supplyAsync", "runAsync",
            "startVirtualThread", "start", "unstarted", "<init>");
    private static final Set<String> KINDS = Set.of("Ljava/lang/Runnable;", "Ljava/util/concurrent/Callable;",
            "Ljava/util/function/Supplier;");

    /** Before a call that starts work, replaces the work on the stack. */
    static void connect(GeneratorAdapter code, String owner, String name, String descriptor) {
        if (!METHODS.contains(name) || !owner.startsWith("java/util/concurrent/") && !owner.startsWith("java/lang/Thread")) {
            return;
        }
        String parameters = descriptor.substring(1, descriptor.indexOf(')'));
        String kind = KINDS.stream().filter(parameters::startsWith).findFirst().orElse(null);
        if (kind == null) {
            return;
        }
        String rest = parameters.substring(kind.length());
        if (!rest.isEmpty() && !rest.equals("Ljava/util/concurrent/Executor;") && !rest.equals("Ljava/lang/String;")) {
            return;
        }
        if (!rest.isEmpty()) {
            code.swap();
        }
        code.visitMethodInsn(Opcodes.INVOKESTATIC, "io/github/gnp50/spanscope/agent/Tasks", "wrap",
                "(" + kind + ")" + kind, false);
        if (!rest.isEmpty()) {
            code.swap();
        }
    }

    /** The work, connected with the open call. */
    public static Runnable wrap(Runnable work) {
        Fork fork = work == null ? null : Fork.begin();
        return fork == null ? work : () -> {
            Fork.Attachment attachment = fork.attach();
            try {
                work.run();
            } finally {
                fork.detach(attachment);
                fork.release();
            }
        };
    }

    /** The work, connected with the open call. */
    public static <T> Callable<T> wrap(Callable<T> work) {
        Fork fork = work == null ? null : Fork.begin();
        return fork == null ? work : () -> {
            Fork.Attachment attachment = fork.attach();
            try {
                return work.call();
            } finally {
                fork.detach(attachment);
                fork.release();
            }
        };
    }

    /** The work, connected with the open call. */
    public static <T> Supplier<T> wrap(Supplier<T> work) {
        Fork fork = work == null ? null : Fork.begin();
        return fork == null ? work : () -> {
            Fork.Attachment attachment = fork.attach();
            try {
                return work.get();
            } finally {
                fork.detach(attachment);
                fork.release();
            }
        };
    }
}
