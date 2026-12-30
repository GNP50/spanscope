package io.github.gnp50.spanscope.agent;

import static org.objectweb.asm.Opcodes.*;

import io.github.gnp50.spanscope.internal.InlineLines;
import io.github.gnp50.spanscope.internal.Place;
import java.io.IOException;
import java.io.InputStream;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;
import org.objectweb.asm.ClassReader;
import org.objectweb.asm.Type;
import org.objectweb.asm.tree.AbstractInsnNode;
import org.objectweb.asm.tree.ClassNode;
import org.objectweb.asm.tree.FieldInsnNode;
import org.objectweb.asm.tree.InsnList;
import org.objectweb.asm.tree.InvokeDynamicInsnNode;
import org.objectweb.asm.tree.JumpInsnNode;
import org.objectweb.asm.tree.LabelNode;
import org.objectweb.asm.tree.LdcInsnNode;
import org.objectweb.asm.tree.LineNumberNode;
import org.objectweb.asm.tree.LocalVariableNode;
import org.objectweb.asm.tree.MethodInsnNode;
import org.objectweb.asm.tree.MethodNode;
import org.objectweb.asm.tree.MultiANewArrayInsnNode;
import org.objectweb.asm.tree.VarInsnNode;
import org.objectweb.asm.tree.analysis.Analyzer;
import org.objectweb.asm.tree.analysis.AnalyzerException;
import org.objectweb.asm.tree.analysis.Frame;
import org.objectweb.asm.tree.analysis.Interpreter;
import org.objectweb.asm.tree.analysis.Value;

/**
 * Finds where a method reads, writes, or calls a field of an argument that it tracks, and marks
 * these places. It follows the meaning of {@code #[derive(Tracked)]} in Rust: only the code of
 * the method counts, the longest path of an expression counts once, and {@code x.f += 1} is one
 * write. What a local variable or another method holds is no longer followed.
 */
final class Accesses {
    /** The owner of the marks, which the adapter turns into calls. */
    static final String MARK = "spanscope/Mark";

    private static final int MAX_SITES = 1024;

    /** A value on the stack: a part of the argument at `position`, or of nothing when -1. */
    private record Operand(int size, int position, String path, boolean isCompound) implements Value {
        static final Operand ONE = new Operand(1, -1, null, false);
        static final Operand TWO = new Operand(2, -1, null, false);

        static Operand of(int size) {
            return size == 2 ? TWO : ONE;
        }

        @Override
        public int getSize() {
            return size;
        }

        boolean isPlace() {
            return position >= 0;
        }

        /** `isCompound` marks the old value of `x.f += 1`, which only the write counts. */
        Operand field(String name, int size, boolean isCompound) {
            return new Operand(size, position, path.isEmpty() ? name : path + "." + name, isCompound);
        }

        Operand element(int size, boolean isCompound) {
            return new Operand(size, position, path + "[*]", isCompound);
        }
    }

    /** Whether a compiler has just copied what this instruction takes. */
    private static boolean followsDup(AbstractInsnNode one) {
        AbstractInsnNode before = one.getPrevious();
        while (before != null && before.getOpcode() < 0) {
            before = before.getPrevious();
        }
        return before != null && (before.getOpcode() == DUP || before.getOpcode() == DUP2);
    }

    /** What a method of another class stands for. */
    private enum Kind { GETTER, SETTER, EXTENSION, OTHER }

    private record Callee(Kind kind, String field) {
        static final Callee OTHER = new Callee(Kind.OTHER, null);
    }

    private final ClassLoader loader;
    private final Map<String, ClassNode> classes = new HashMap<>();
    private final Map<String, Callee> callees = new HashMap<>();

    Accesses(ClassLoader loader) {
        this.loader = loader;
    }

    /** Marks the method. `tracked` holds texts such as "cart" or "order.cart". */
    void mark(ClassNode owner, MethodNode method, int place, String[] tracked, List<String> parameters)
            throws AnalyzerException {
        boolean isStatic = (method.access & ACC_STATIC) != 0;
        Map<Integer, Integer> slots = new HashMap<>();
        Type[] types = Type.getArgumentTypes(method.desc);
        int slot = 0;
        if (!isStatic) {
            slots.put(slot++, 0);
        }
        for (int at = 0; at < types.length; at++) {
            slots.put(slot, at + 1);
            slot += types[at].getSize();
        }
        List<int[]> arguments = new ArrayList<>();
        List<String> prefixes = new ArrayList<>();
        for (int at = 0; at < tracked.length; at++) {
            String[] steps = tracked[at].split("\\.", 2);
            int parameter = parameters.indexOf(steps[0]);
            if (parameter >= 0 || steps[0].equals("this")) {
                arguments.add(new int[] {parameter + 1, at});
                prefixes.add(steps.length > 1 ? steps[1] : "");
            }
        }
        Flow flow = new Flow(slots);
        Frame<Operand>[] frames = new Analyzer<>(flow).analyze(owner.name, method);
        AbstractInsnNode[] code = method.instructions.toArray();
        Marks marks = new Marks(owner, method, place, arguments, prefixes);
        // The marks move the instructions, so their places are remembered first.
        Map<AbstractInsnNode, Integer> positions = new IdentityHashMap<>();
        for (int at = 0; at < code.length; at++) {
            positions.put(code[at], at);
        }
        for (int at = 0; at < code.length; at++) {
            AbstractInsnNode one = code[at];
            if (one instanceof LineNumberNode line) {
                marks.line = owner.sourceDebug == null ? line.line
                        : InlineLines.outside(owner.sourceDebug, line.line);
            }
            Frame<Operand> frame = frames[at];
            if (frame == null || one.getOpcode() < 0) {
                continue;
            }
            uses(marks, one, frame);
            merged(marks, flow, one, frame, at + 1 < code.length ? code[at + 1] : null, frames, positions);
        }
    }

    /** A value that goes into a branch that others join is used there: nothing follows it further. */
    private void merged(Marks marks, Flow flow, AbstractInsnNode one, Frame<Operand> frame, AbstractInsnNode next,
            Frame<Operand>[] frames, Map<AbstractInsnNode, Integer> positions) throws AnalyzerException {
        int opcode = one.getOpcode();
        boolean isJump = opcode == GOTO;
        if (!isJump && (!(next instanceof LabelNode) || opcode >= TABLESWITCH && opcode <= RETURN
                || opcode == ATHROW)) {
            return;
        }
        int target = positions.get(isJump ? ((JumpInsnNode) one).label : next);
        Frame<Operand> after = new Frame<>(frame);
        after.execute(one, flow);
        Frame<Operand> there = frames[target];
        if (there == null) {
            return;
        }
        for (int at = 0; at < Math.min(after.getStackSize(), there.getStackSize()); at++) {
            if (after.getStack(at).isPlace() && !there.getStack(at).isPlace()) {
                marks.use(isJump ? one : next, after.getStack(at));
            }
        }
    }

    /** Marks what one instruction takes from the stack. */
    private void uses(Marks marks, AbstractInsnNode one, Frame<Operand> frame) {
        int opcode = one.getOpcode();
        int size = frame.getStackSize();
        if (one instanceof MethodInsnNode call) {
            invocation(marks, call, frame);
        } else if (one instanceof InvokeDynamicInsnNode dynamic) {
            take(marks, one, frame, Type.getArgumentTypes(dynamic.desc).length);
        } else if (one instanceof MultiANewArrayInsnNode array) {
            take(marks, one, frame, array.dims);
        } else if (opcode == PUTFIELD) {
            marks.use(one, frame.getStack(size - 1));
            Operand object = frame.getStack(size - 2);
            if (object.isPlace()) {
                marks.write(one, object.field(((FieldInsnNode) one).name, 1, false));
            }
        } else if (opcode >= IASTORE && opcode <= SASTORE) {
            take(marks, one, frame, 2);
            Operand array = frame.getStack(size - 3);
            if (array.isPlace()) {
                marks.write(one, array.element(1, false));
            }
        } else if (opcode >= IALOAD && opcode <= SALOAD) {
            take(marks, one, frame, 1);
        } else if (opcode >= ISTORE && opcode <= ASTORE) {
            take(marks, one, frame, 1);
        } else if (opcode >= IADD && opcode <= DREM || opcode >= ISHL && opcode <= LXOR
                || opcode >= LCMP && opcode <= DCMPG || opcode >= IF_ICMPEQ && opcode <= IF_ACMPNE) {
            take(marks, one, frame, 2);
        } else if (opcode >= INEG && opcode <= DNEG || opcode >= I2L && opcode <= I2S
                || opcode >= IFEQ && opcode <= IFLE || opcode >= TABLESWITCH && opcode <= ARETURN
                || opcode == PUTSTATIC || opcode == NEWARRAY || opcode == ANEWARRAY || opcode == ARRAYLENGTH
                || opcode == ATHROW || opcode == INSTANCEOF || opcode == IFNONNULL
                || opcode == IFNULL && !followsDup(one)) {
            // `a?.b` compares a copy with null and goes on with the value itself.
            take(marks, one, frame, 1);
        }
    }

    private void take(Marks marks, AbstractInsnNode one, Frame<Operand> frame, int count) {
        for (int at = frame.getStackSize() - count; at < frame.getStackSize(); at++) {
            marks.use(one, frame.getStack(at));
        }
    }

    private void invocation(Marks marks, MethodInsnNode call, Frame<Operand> frame) {
        int count = Type.getArgumentTypes(call.desc).length;
        boolean isStatic = call.getOpcode() == INVOKESTATIC;
        int first = frame.getStackSize() - count;
        // Checks that a compiler puts in are no use of the value.
        if (call.owner.equals("kotlin/jvm/internal/Intrinsics") && call.name.startsWith("check")
                || call.name.equals("requireNonNull") && call.owner.equals("java/util/Objects") && count == 1
                        && followsDup(call)
                || call.name.equals("getClass") && count == 0 && followsDup(call)
                || isUnboxing(call)) {
            return;
        }
        Callee callee = callee(call);
        Operand receiver = isStatic ? null : frame.getStack(first - 1);
        if (callee.kind == Kind.GETTER) {
            return;
        }
        if (callee.kind == Kind.SETTER) {
            take(marks, call, frame, 1);
            if (receiver.isPlace()) {
                marks.write(call, receiver.field(callee.field, 1, false));
            }
            return;
        }
        if (callee.kind == Kind.EXTENSION && count > 0) {
            marks.call(call, frame.getStack(first));
            take(marks, call, frame, count - 1);
            return;
        }
        // A `for` over a collection reads it.
        if (receiver != null && call.name.equals("iterator") && count == 0) {
            marks.use(call, receiver);
        } else if (receiver != null) {
            marks.call(call, receiver);
        }
        take(marks, call, frame, count);
    }

    private static boolean isUnboxing(MethodInsnNode call) {
        return call.name.endsWith("Value") && call.desc.startsWith("()") && (call.owner.equals("java/lang/Number")
                || call.owner.equals("java/lang/Integer") || call.owner.equals("java/lang/Long")
                || call.owner.equals("java/lang/Double") || call.owner.equals("java/lang/Float")
                || call.owner.equals("java/lang/Short") || call.owner.equals("java/lang/Byte")
                || call.owner.equals("java/lang/Boolean") || call.owner.equals("java/lang/Character"));
    }

    /** What Kotlin makes of a property and of an extension function, which source code shows otherwise. */
    private Callee callee(MethodInsnNode call) {
        if (call.owner.startsWith("[") || call.name.startsWith("<") || call.owner.startsWith("java/")) {
            return Callee.OTHER;
        }
        return callees.computeIfAbsent(call.owner + "." + call.name + call.desc, key -> {
            ClassNode type = type(call.owner);
            while (type != null && isKotlin(type)) {
                for (MethodNode method : type.methods) {
                    if (method.name.equals(call.name) && method.desc.equals(call.desc)) {
                        return classify(method);
                    }
                }
                type = type.superName == null ? null : type(type.superName);
            }
            return Callee.OTHER;
        });
    }

    private static boolean isKotlin(ClassNode type) {
        return type.visibleAnnotations != null && type.visibleAnnotations.stream()
                .map(annotation -> annotation.desc).anyMatch("Lkotlin/Metadata;"::equals);
    }

    private ClassNode type(String name) {
        return classes.computeIfAbsent(name, key -> {
            try (InputStream content = loader.getResourceAsStream(key + ".class")) {
                if (content == null) {
                    return null;
                }
                ClassNode type = new ClassNode();
                new ClassReader(content).accept(type, ClassReader.SKIP_FRAMES);
                return type;
            } catch (IOException | RuntimeException error) {
                return null;
            }
        });
    }

    private static Callee classify(MethodNode method) {
        Type[] arguments = Type.getArgumentTypes(method.desc);
        if ((method.access & ACC_STATIC) != 0) {
            if (method.localVariables != null) {
                for (LocalVariableNode variable : method.localVariables) {
                    String name = variable.name;
                    if (variable.index == 0 && arguments.length > 0
                            && (name.startsWith("$this$") || name.equals("$receiver") || name.equals("<this>"))) {
                        return new Callee(Kind.EXTENSION, null);
                    }
                }
            }
            return Callee.OTHER;
        }
        List<AbstractInsnNode> code = new ArrayList<>();
        for (AbstractInsnNode one : method.instructions) {
            if (one.getOpcode() >= 0) {
                code.add(one);
            }
        }
        // The check of a parameter that is not null.
        if (code.size() > 3 && code.get(2) instanceof MethodInsnNode check
                && check.owner.equals("kotlin/jvm/internal/Intrinsics")) {
            code = code.subList(3, code.size());
        }
        boolean isOwn = !code.isEmpty() && code.get(0).getOpcode() == ALOAD && ((VarInsnNode) code.get(0)).var == 0;
        if (isOwn && arguments.length == 0 && code.size() == 3 && code.get(1).getOpcode() == GETFIELD
                && code.get(2).getOpcode() >= IRETURN && code.get(2).getOpcode() <= ARETURN) {
            return new Callee(Kind.GETTER, ((FieldInsnNode) code.get(1)).name);
        }
        if (isOwn && arguments.length == 1 && code.size() == 4 && code.get(1) instanceof VarInsnNode value
                && value.var == 1 && code.get(2).getOpcode() == PUTFIELD && code.get(3).getOpcode() == RETURN) {
            return new Callee(Kind.SETTER, ((FieldInsnNode) code.get(2)).name);
        }
        return Callee.OTHER;
    }

    /** Puts the marks into the method. */
    private static final class Marks {
        private final ClassNode owner;
        private final MethodNode method;
        private final int place;
        private final List<int[]> arguments;
        private final List<String> prefixes;
        private int sites;
        int line;

        Marks(ClassNode owner, MethodNode method, int place, List<int[]> arguments, List<String> prefixes) {
            this.owner = owner;
            this.method = method;
            this.place = place;
            this.arguments = arguments;
            this.prefixes = prefixes;
        }

        /** The value is read, or passed on whole when it is the argument itself. */
        void use(AbstractInsnNode before, Operand value) {
            if (value.isPlace() && !value.isCompound) {
                add(before, value, -1);
            }
        }

        void call(AbstractInsnNode before, Operand value) {
            if (value.isPlace()) {
                add(before, value, Place.CALL);
            }
        }

        void write(AbstractInsnNode before, Operand value) {
            add(before, value, Place.WRITE);
        }

        private void add(AbstractInsnNode before, Operand value, int how) {
            int argument = -1;
            String path = null;
            for (int at = 0; at < arguments.size(); at++) {
                String prefix = prefixes.get(at);
                if (arguments.get(at)[0] != value.position) {
                    continue;
                }
                String rest = null;
                if (prefix.isEmpty() || value.path.equals(prefix)) {
                    rest = prefix.isEmpty() ? value.path : "";
                } else if (value.path.startsWith(prefix + ".")) {
                    rest = value.path.substring(prefix.length() + 1);
                } else if (value.path.startsWith(prefix + "[")) {
                    rest = value.path.substring(prefix.length());
                }
                // The longest tracked path says whose field it is.
                if (rest != null && (path == null || rest.length() < path.length())) {
                    argument = arguments.get(at)[1];
                    path = rest;
                }
            }
            if (path == null || sites >= MAX_SITES) {
                return;
            }
            if (how < 0) {
                how = path.isEmpty() ? Place.CALL : Place.READ;
            }
            InsnList mark = new InsnList();
            mark.add(new LdcInsnNode(Place.access(place, argument, path, how, line)));
            mark.add(new MethodInsnNode(INVOKESTATIC, MARK, "touch", "(I)V", false));
            method.instructions.insertBefore(before, mark);
            sites++;
        }
    }

    /** Follows the parts of the arguments through the stack. */
    private final class Flow extends Interpreter<Operand> {
        private final Map<Integer, Integer> slots;

        Flow(Map<Integer, Integer> slots) {
            super(ASM9);
            this.slots = slots;
        }

        @Override
        public Operand newValue(Type type) {
            if (type == Type.VOID_TYPE) {
                return null;
            }
            return Operand.of(type == null ? 1 : type.getSize());
        }

        @Override
        public Operand newParameterValue(boolean isInstanceMethod, int local, Type type) {
            Integer position = slots.get(local);
            return position == null ? newValue(type) : new Operand(type.getSize(), position, "", false);
        }

        @Override
        public Operand newOperation(AbstractInsnNode one) {
            return switch (one.getOpcode()) {
                case LCONST_0, LCONST_1, DCONST_0, DCONST_1 -> Operand.TWO;
                case LDC -> Operand.of(((LdcInsnNode) one).cst instanceof Long
                        || ((LdcInsnNode) one).cst instanceof Double ? 2 : 1);
                case GETSTATIC -> Operand.of(Type.getType(((FieldInsnNode) one).desc).getSize());
                default -> Operand.ONE;
            };
        }

        @Override
        public Operand copyOperation(AbstractInsnNode one, Operand value) {
            int opcode = one.getOpcode();
            return opcode >= ISTORE && opcode <= ASTORE ? Operand.of(value.size) : value;
        }

        @Override
        public Operand unaryOperation(AbstractInsnNode one, Operand value) {
            return switch (one.getOpcode()) {
                case CHECKCAST -> value;
                case GETFIELD -> {
                    int size = Type.getType(((FieldInsnNode) one).desc).getSize();
                    yield value.isPlace() ? value.field(((FieldInsnNode) one).name, size, followsDup(one))
                            : Operand.of(size);
                }
                case LNEG, DNEG, I2L, I2D, L2D, F2L, F2D, D2L -> Operand.TWO;
                default -> Operand.ONE;
            };
        }

        @Override
        public Operand binaryOperation(AbstractInsnNode one, Operand left, Operand right) {
            int size = switch (one.getOpcode()) {
                case LALOAD, DALOAD, LADD, DADD, LSUB, DSUB, LMUL, DMUL, LDIV, DDIV, LREM, DREM,
                        LSHL, LSHR, LUSHR, LAND, LOR, LXOR -> 2;
                default -> 1;
            };
            boolean isElement = one.getOpcode() >= IALOAD && one.getOpcode() <= SALOAD;
            return isElement && left.isPlace() ? left.element(size, followsDup(one)) : Operand.of(size);
        }

        @Override
        public Operand ternaryOperation(AbstractInsnNode one, Operand first, Operand second, Operand third) {
            return null;
        }

        @Override
        public Operand naryOperation(AbstractInsnNode one, List<? extends Operand> values) {
            if (one instanceof MultiANewArrayInsnNode) {
                return Operand.ONE;
            }
            String descriptor = one instanceof MethodInsnNode call ? call.desc : ((InvokeDynamicInsnNode) one).desc;
            Type result = Type.getReturnType(descriptor);
            if (one instanceof MethodInsnNode call && call.getOpcode() != INVOKESTATIC && values.get(0).isPlace()) {
                Callee callee = callee(call);
                if (callee.kind == Kind.GETTER) {
                    return values.get(0).field(callee.field, result.getSize(), followsDup(one));
                }
            }
            if (one instanceof MethodInsnNode call && values.size() == 1 && values.get(0).isPlace()
                    && isUnboxing(call)) {
                Operand boxed = values.get(0);
                return new Operand(result.getSize(), boxed.position, boxed.path, boxed.isCompound);
            }
            return newValue(result);
        }

        @Override
        public void returnOperation(AbstractInsnNode one, Operand value, Operand expected) {}

        @Override
        public Operand merge(Operand first, Operand second) {
            return first.equals(second) ? first : Operand.of(Math.min(first.size, second.size));
        }
    }
}
