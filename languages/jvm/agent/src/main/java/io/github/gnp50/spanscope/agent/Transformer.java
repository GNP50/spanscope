package io.github.gnp50.spanscope.agent;

import io.github.gnp50.spanscope.Trace;
import io.github.gnp50.spanscope.internal.Collector;
import io.github.gnp50.spanscope.internal.Place;
import io.github.gnp50.spanscope.internal.Site;
import java.io.IOException;
import java.io.InputStream;
import java.lang.instrument.ClassFileTransformer;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.Proxy;
import java.nio.charset.StandardCharsets;
import java.security.CodeSource;
import java.security.ProtectionDomain;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.jar.Attributes;
import java.util.jar.JarFile;
import java.util.jar.Manifest;
import org.objectweb.asm.ClassReader;
import org.objectweb.asm.ClassVisitor;
import org.objectweb.asm.ClassWriter;
import org.objectweb.asm.Label;
import org.objectweb.asm.MethodVisitor;
import org.objectweb.asm.Opcodes;
import org.objectweb.asm.Type;
import org.objectweb.asm.commons.AdviceAdapter;
import org.objectweb.asm.tree.AbstractInsnNode;
import org.objectweb.asm.tree.AnnotationNode;
import org.objectweb.asm.tree.ClassNode;
import org.objectweb.asm.tree.JumpInsnNode;
import org.objectweb.asm.tree.LineNumberNode;
import org.objectweb.asm.tree.LocalVariableNode;
import org.objectweb.asm.tree.MethodInsnNode;
import org.objectweb.asm.tree.MethodNode;
import org.objectweb.asm.tree.analysis.AnalyzerException;

/** Puts the calls of spanscope into methods while they are loaded. */
final class Transformer implements ClassFileTransformer {
    private static final String MARK = Type.getDescriptor(Trace.class);
    private static final byte[] MARK_BYTES = MARK.getBytes(StandardCharsets.UTF_8);
    private static final Type PLACE = Type.getType(Place.class);
    private static final String SPAN = "Lio/github/gnp50/spanscope/Span;";
    private static final String CONTINUATION = "Lkotlin/coroutines/Continuation;";
    private static final String SUSPENDED = "io/github/gnp50/spanscope/kotlin/Suspended";

    private final Agent.Selection selection;
    private boolean hasWarned;

    Transformer(Agent.Selection selection) {
        this.selection = selection;
    }

    /** What to do with a method. */
    private record Plan(int place, boolean isMarked, boolean readsArguments, boolean readsResult,
            boolean isSuspending, String[] tracked, List<String> parameters) {}

    @Override
    public byte[] transform(ClassLoader loader, String name, Class<?> before, ProtectionDomain domain, byte[] code) {
        if (loader == null || name == null || before != null || isForeign(name)) {
            return null;
        }
        boolean isWhole = selection.hasAny() && selection.contains(name.replace('/', '.'), location(domain));
        if (!isWhole && !contains(code, MARK_BYTES)) {
            return null;
        }
        try {
            return change(loader, code, isWhole);
        } catch (Throwable error) {
            // The JVM would hide it.
            Collector.warn(name.replace('/', '.') + " is not measured: " + error);
            return null;
        }
    }

    private static boolean isForeign(String name) {
        for (String start : new String[] {"java/", "javax/", "jdk/", "sun/", "com/sun/", "kotlin/", "kotlinx/",
            "io/github/gnp50/spanscope/"}) {
            if (name.startsWith(start)) {
                return true;
            }
        }
        return false;
    }

    private static String location(ProtectionDomain domain) {
        CodeSource source = domain == null ? null : domain.getCodeSource();
        return source == null || source.getLocation() == null ? null : source.getLocation().toString();
    }

    private static boolean contains(byte[] all, byte[] part) {
        search:
        for (int at = 0; at <= all.length - part.length; at++) {
            for (int step = 0; step < part.length; step++) {
                if (all[at + step] != part[step]) {
                    continue search;
                }
            }
            return true;
        }
        return false;
    }

    private byte[] change(ClassLoader loader, byte[] code, boolean isWhole) {
        ClassReader reader = new ClassReader(code);
        ClassNode type = new ClassNode();
        reader.accept(type, ClassReader.SKIP_FRAMES);
        if ((type.version & 0xffff) < Opcodes.V1_7) {
            Collector.warn(type.name.replace('/', '.') + " is not measured: it was compiled for Java 6 or older");
            return null;
        }
        // Classes that the Kotlin compiler makes: their methods run once for each step.
        boolean isReal = !type.superName.startsWith("kotlin/coroutines/") && !type.superName.startsWith("kotlin/jvm/");
        Map<String, Plan> plans = new HashMap<>();
        for (MethodNode method : type.methods) {
            Plan plan = plan(loader, type, method, isWhole && isReal);
            if (plan != null) {
                plans.put(method.name + method.desc, plan);
            }
        }
        if (plans.isEmpty()) {
            return null;
        }
        boolean isTracking = plans.values().stream().anyMatch(plan -> plan.tracked.length > 0);
        if (isTracking) {
            // The methods are marked before they are changed, so the class is read with its frames.
            type = new ClassNode();
            reader.accept(type, ClassReader.EXPAND_FRAMES);
            markAccesses(loader, type, plans);
        }
        ClassWriter writer = new ClassWriter(reader, ClassWriter.COMPUTE_MAXS);
        ClassVisitor visitor = new ClassVisitor(Opcodes.ASM9, writer) {
            @Override
            public MethodVisitor visitMethod(int access, String name, String descriptor, String signature,
                    String[] exceptions) {
                MethodVisitor inner = super.visitMethod(access, name, descriptor, signature, exceptions);
                Plan plan = plans.get(name + descriptor);
                return plan == null ? inner : new Method(inner, access, name, descriptor, plan, isWhole);
            }
        };
        if (isTracking) {
            type.accept(visitor);
        } else {
            reader.accept(visitor, ClassReader.EXPAND_FRAMES);
        }
        return writer.toByteArray();
    }

    /** Where the tracked arguments are read and written. Without it they are still compared. */
    private static void markAccesses(ClassLoader loader, ClassNode type, Map<String, Plan> plans) {
        Accesses accesses = new Accesses(loader);
        for (MethodNode method : type.methods) {
            Plan plan = plans.get(method.name + method.desc);
            if (plan != null && plan.tracked.length > 0) {
                try {
                    accesses.mark(type, method, plan.place, plan.tracked, plan.parameters);
                } catch (AnalyzerException | RuntimeException error) {
                    Collector.warn(type.name.replace('/', '.') + "." + method.name
                            + ": single reads and writes are not counted: " + error);
                }
            }
        }
    }

    private Plan plan(ClassLoader loader, ClassNode type, MethodNode method, boolean isWhole) {
        if ((method.access & (Opcodes.ACC_ABSTRACT | Opcodes.ACC_NATIVE)) != 0 || method.name.equals("<clinit>")) {
            return null;
        }
        Trace options = options(method);
        if (options == null) {
            boolean isGenerated = (method.access & (Opcodes.ACC_SYNTHETIC | Opcodes.ACC_BRIDGE)) != 0
                    && !method.name.startsWith("lambda$");
            if (!isWhole || isGenerated || !doesWork(method)) {
                return null;
            }
        }
        boolean isSuspending = method.desc.endsWith(CONTINUATION + ")Ljava/lang/Object;");
        if (isSuspending && loader.getResource(SUSPENDED + ".class") == null) {
            if (!hasWarned) {
                hasWarned = true;
                Collector.warn("suspend functions are not measured: add the package spanscope-kotlin");
            }
            return null;
        }
        boolean isMain = method.name.equals("main") && isEntry(loader, type, method);
        String name = options != null && !options.name().isEmpty() ? options.name()
                : displayName(type.name, method.name);
        List<String> parameters = parameters(method, isSuspending);
        int place = Place.add(name, Site.file(type.name.replace('/', '.'), type.sourceFile), line(method), options,
                options != null ? options.root() : isMain, parameters);
        // A constructor tracks an object that is not there yet, and a suspend function tracks nothing.
        String[] tracked = options == null || isSuspending || method.name.equals("<init>") ? new String[0]
                : options.track();
        return new Plan(place, options != null, Place.readsArguments(options), Place.readsResult(options),
                isSuspending, tracked, parameters);
    }

    /** Whether a method with the name main is where a program begins. */
    private static boolean isEntry(ClassLoader loader, ClassNode type, MethodNode method) {
        boolean isStatic = (method.access & Opcodes.ACC_STATIC) != 0;
        if (isStatic && (method.desc.startsWith("([Ljava/lang/String;)V")
                || method.desc.startsWith("([Ljava/lang/String;" + CONTINUATION))) {
            return true;
        }
        // For a Kotlin main without arguments, the compiler adds the main that Java wants.
        if (isStatic && (method.desc.equals("()V") || method.desc.equals("(" + CONTINUATION + ")Ljava/lang/Object;"))
                && type.methods.stream().anyMatch(other -> other.name.equals("main")
                        && other.desc.equals("([Ljava/lang/String;)V") && (other.access & Opcodes.ACC_SYNTHETIC) != 0)) {
            return true;
        }
        // Since Java 21, a main may have no arguments or need an object. Only that of the started class counts.
        return (type.name + method.desc).equals(launched(loader));
    }

    /** The class and descriptor of the main that java calls, or null. */
    private static String launched(ClassLoader loader) {
        String start = startedClass();
        for (String descriptor : new String[] {"([Ljava/lang/String;)V", "()V"}) {
            // It may come from a class above the started one.
            for (String name = start; name != null && !isForeign(name);) {
                try (InputStream code = loader.getResourceAsStream(name + ".class")) {
                    if (code == null) {
                        break;
                    }
                    ClassNode type = new ClassNode();
                    new ClassReader(code).accept(type, ClassReader.SKIP_CODE);
                    if (type.methods.stream().anyMatch(method -> method.name.equals("main")
                            && method.desc.equals(descriptor)
                            && (method.access & (Opcodes.ACC_PRIVATE | Opcodes.ACC_SYNTHETIC)) == 0)) {
                        return name + descriptor;
                    }
                    name = type.superName;
                } catch (IOException error) {
                    break;
                }
            }
        }
        return null;
    }

    /** The class that java was started with, with slashes, or null. */
    private static String startedClass() {
        String name = System.getProperty("jdk.module.main.class");
        String command = System.getProperty("sun.java.command", "");
        String path = System.getProperty("java.class.path", "");
        if (name == null && path.endsWith(".jar") && command.startsWith(path)) {
            // java -jar: the manifest names it.
            try (JarFile jar = new JarFile(path)) {
                Manifest manifest = jar.getManifest();
                name = manifest == null ? null : manifest.getMainAttributes().getValue(Attributes.Name.MAIN_CLASS);
            } catch (IOException error) {
                return null;
            }
        } else if (name == null) {
            name = command.split(" ", 2)[0];
        }
        return name == null || name.isEmpty() ? null : name.trim().replace('.', '/');
    }

    private static String displayName(String type, String method) {
        String shown = type.substring(type.lastIndexOf('/') + 1).replace('$', '.');
        if (method.equals("<init>")) {
            return shown + ".new";
        }
        // The functions of a Kotlin file without a class.
        return shown.endsWith("Kt") ? method : shown + "." + method;
    }

    private static int line(MethodNode method) {
        for (AbstractInsnNode one : method.instructions) {
            if (one instanceof LineNumberNode line) {
                return line.line;
            }
        }
        return 0;
    }

    /** False when it calls nothing and has no loop: measuring it would cost more than it takes. */
    private static boolean doesWork(MethodNode method) {
        for (AbstractInsnNode one : method.instructions) {
            if (one instanceof MethodInsnNode call && !call.name.equals("<init>")
                    || one instanceof JumpInsnNode jump
                            && method.instructions.indexOf(jump.label) < method.instructions.indexOf(one)) {
                return true;
            }
        }
        return false;
    }

    private static List<String> parameters(MethodNode method, boolean isSuspending) {
        Type[] types = Type.getArgumentTypes(method.desc);
        int count = types.length - (isSuspending ? 1 : 0);
        List<String> names = new ArrayList<>();
        int slot = (method.access & Opcodes.ACC_STATIC) != 0 ? 0 : 1;
        for (int at = 0; at < count; at++) {
            String name = "#" + at;
            if (method.parameters != null && method.parameters.size() == types.length) {
                name = method.parameters.get(at).name;
            } else if (method.localVariables != null) {
                for (LocalVariableNode variable : method.localVariables) {
                    if (variable.index == slot && method.instructions.indexOf(variable.start) <= 2) {
                        name = variable.name;
                    }
                }
            }
            names.add(name);
            slot += types[at].getSize();
        }
        return names;
    }

    /** The annotation of a method, without loading its class. */
    private static Trace options(MethodNode method) {
        if (method.visibleAnnotations == null) {
            return null;
        }
        for (AnnotationNode annotation : method.visibleAnnotations) {
            if (annotation.desc.equals(MARK)) {
                Map<String, Object> values = new HashMap<>();
                for (int at = 0; annotation.values != null && at < annotation.values.size(); at += 2) {
                    Object value = annotation.values.get(at + 1);
                    values.put((String) annotation.values.get(at),
                            value instanceof List<?> list ? list.toArray(String[]::new) : value);
                }
                InvocationHandler handler = (proxy, option, arguments) ->
                        values.getOrDefault(option.getName(), option.getDefaultValue());
                return (Trace) Proxy.newProxyInstance(Trace.class.getClassLoader(), new Class<?>[] {Trace.class}, handler);
            }
        }
        return null;
    }

    private static final class Method extends AdviceAdapter {
        private final Plan plan;
        private final boolean isWhole;
        private final Type result;
        private final boolean isConstructor;
        private final Label begin = new Label();
        private final Label handler = new Label();
        private int span = -1;

        Method(MethodVisitor inner, int access, String name, String descriptor, Plan plan, boolean isWhole) {
            super(Opcodes.ASM9, inner, access, name, descriptor);
            this.plan = plan;
            this.isWhole = isWhole;
            result = Type.getReturnType(descriptor);
            isConstructor = name.equals("<init>");
        }

        private Type spanType() {
            return plan.isSuspending ? Type.getObjectType(SUSPENDED) : Type.getType(SPAN);
        }

        @Override
        public void visitCode() {
            super.visitCode();
            if (isConstructor) {
                span = newLocal(spanType());
                mv.visitInsn(ACONST_NULL);
                storeLocal(span);
            }
        }

        @Override
        protected void onMethodEnter() {
            if (span < 0) {
                span = newLocal(spanType());
            }
            if (plan.readsArguments) {
                call(PLACE.getInternalName(), "hold", "()V");
            }
            push(plan.place);
            int parameters = getArgumentTypes().length;
            if (plan.readsArguments) {
                values(plan.isSuspending ? parameters - 1 : parameters);
            } else if (plan.isSuspending) {
                visitInsn(ACONST_NULL);
            }
            if (plan.isSuspending) {
                loadArg(parameters - 1);
                call(SUSPENDED, "enter", "(I[Ljava/lang/Object;" + CONTINUATION + ")L" + SUSPENDED + ";");
                storeLocal(span);
                loadLocal(span);
                loadArg(parameters - 1);
                call(SUSPENDED, "continuation", "(L" + SUSPENDED + ";" + CONTINUATION + ")" + CONTINUATION);
                storeArg(parameters - 1);
            } else {
                call(PLACE.getInternalName(), "enter", (plan.readsArguments ? "(I[Ljava/lang/Object;)" : "(I)") + SPAN);
                storeLocal(span);
            }
            if (plan.readsArguments) {
                call(PLACE.getInternalName(), "release", "()V");
            }
            visitLabel(begin);
        }

        /** An array of the object and the arguments. */
        private void values(int parameters) {
            push(parameters + 1);
            newArray(Type.getType(Object.class));
            if ((methodAccess & ACC_STATIC) == 0) {
                dup();
                push(0);
                loadThis();
                arrayStore(Type.getType(Object.class));
            }
            for (int at = 0; at < parameters; at++) {
                dup();
                push(at + 1);
                loadArg(at);
                valueOf(getArgumentTypes()[at]);
                arrayStore(Type.getType(Object.class));
            }
        }

        private void call(String owner, String name, String descriptor) {
            mv.visitMethodInsn(INVOKESTATIC, owner, name, descriptor, false);
        }

        @Override
        protected void onMethodExit(int opcode) {
            if (opcode == ATHROW) {
                // The handler sees it.
                return;
            }
            if (plan.isSuspending) {
                dup();
                loadLocal(span);
                call(SUSPENDED, "exit", "(Ljava/lang/Object;L" + SUSPENDED + ";)V");
            } else if (plan.readsResult && !result.equals(Type.VOID_TYPE)) {
                call(PLACE.getInternalName(), "hold", "()V");
                if (result.getSize() == 2) {
                    dup2();
                } else {
                    dup();
                }
                valueOf(result);
                loadLocal(span);
                call(PLACE.getInternalName(), "exit", "(Ljava/lang/Object;" + SPAN + ")V");
                call(PLACE.getInternalName(), "release", "()V");
            } else {
                loadLocal(span);
                call(PLACE.getInternalName(), "exit", "(" + SPAN + ")V");
            }
        }

        @Override
        public void visitMethodInsn(int opcode, String owner, String name, String descriptor, boolean isInterface) {
            if (owner.equals(Accesses.MARK)) {
                loadLocal(span);
                call(PLACE.getInternalName(), "touch", "(I" + SPAN + ")V");
                return;
            }
            if (isWhole) {
                Tasks.connect(this, owner, name, descriptor);
            }
            super.visitMethodInsn(opcode, owner, name, descriptor, isInterface);
        }

        @Override
        public void visitMaxs(int maxStack, int maxLocals) {
            if (span >= 0) {
                super.visitTryCatchBlock(begin, handler, handler, "java/lang/Throwable");
                super.visitLabel(handler);
                super.visitFrame(F_NEW, 0, new Object[0], 1, new Object[] {"java/lang/Throwable"});
                mv.visitInsn(DUP);
                loadLocal(span);
                call(plan.isSuspending ? SUSPENDED : PLACE.getInternalName(), "fail",
                        "(Ljava/lang/Throwable;" + spanType().getDescriptor() + ")V");
                mv.visitInsn(ATHROW);
            }
            super.visitMaxs(maxStack, maxLocals);
        }
    }

}
