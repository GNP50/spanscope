using System;
using System.Collections.Generic;
using System.Linq;
using Mono.Cecil;
using Mono.Cecil.Cil;

namespace GNP50.Spanscope.Weaver;

/// <summary>
/// Finds where a method reads, writes, or calls a field or property of an argument that it
/// tracks. It follows the meaning of <c>#[derive(Tracked)]</c> in Rust: only the code of the method
/// counts, the longest path of an expression counts once, and <c>x.F += 1</c> is one write. What a
/// local variable or another method holds is no longer followed.
/// </summary>
internal sealed class Accesses
{
    private const int Read = 0, Write = 1, Call = 2;
    private const int MaxSites = 1024;

    /// <summary>A part of the argument at <c>Position</c>, or its address.</summary>
    private sealed record Operand(int Position, string Path, bool IsAddress = false, bool IsCompound = false)
    {
        public Operand Member(string name, bool isAddress, bool isCompound) =>
            new(Position, Path.Length == 0 ? name : $"{Path}.{name}", isAddress, isCompound);

        public Operand Element(bool isAddress, bool isCompound) => new(Position, Path + "[*]", isAddress, isCompound);
    }

    public sealed record Site(int Argument, string Path, int How, int Line);

    private enum Kind { Other, Getter, Setter, Indexer, IndexSetter, Extension }

    private readonly MethodDefinition _method;
    private readonly List<(int Position, string Prefix, int Argument)> _tracked = [];
    /// <summary>Parameters that a lambda captures live in fields of a type of the compiler.</summary>
    private readonly Dictionary<FieldDefinition, Operand> _hoisted = [];
    private readonly HashSet<int> _assigned = [];
    private readonly List<(Instruction At, bool IsAfter, int Site)> _marks = [];
    private int _line;

    public List<Site> Sites { get; } = [];

    private Accesses(MethodDefinition method) => _method = method;

    /// <summary>
    /// Puts <c>touch(number)</c> before or after the instructions that reach a tracked field. The
    /// macros of the body must be simplified.
    /// </summary>
    public static List<Site> Mark(MethodDefinition method, string[] tracked, Func<int, Instruction[]> touch)
    {
        var found = new Accesses(method);
        found.Track(tracked);
        if (found._tracked.Count > 0)
        {
            found.Follow();
            found.Insert(touch);
        }
        return found.Sites;
    }

    private void Track(string[] tracked)
    {
        for (int at = 0; at < tracked.Length; at++)
        {
            string[] steps = tracked[at].Split('.', 2);
            ParameterDefinition? parameter = _method.Parameters.FirstOrDefault(one => one.Name == steps[0]);
            int position = parameter != null ? parameter.Index + 1 : steps[0] == "this" && _method.HasThis ? 0 : -1;
            if (position >= 0)
            {
                _tracked.Add((position, steps.Length > 1 ? steps[1] : "", at));
            }
        }
        // A parameter that gets another value no longer stands for what the caller gave.
        foreach (Instruction one in _method.Body.Instructions)
        {
            if (one.OpCode.Code == Code.Starg && one.Operand is ParameterDefinition parameter)
            {
                _assigned.Add(Position(parameter));
            }
        }
    }

    private int Position(ParameterDefinition parameter) =>
        parameter == _method.Body.ThisParameter ? 0 : parameter.Index + 1;

    private void Follow()
    {
        var code = _method.Body.Instructions;
        var states = new Dictionary<Instruction, Operand?[]>();
        var work = new Stack<Instruction>();
        void Reach(Instruction target, Operand?[] stack)
        {
            if (!states.TryGetValue(target, out Operand?[]? known))
            {
                states[target] = stack;
                work.Push(target);
                return;
            }
            var merged = known.Select((one, at) => at < stack.Length && Equals(one, stack[at]) ? one : null).ToArray();
            if (!merged.SequenceEqual(known))
            {
                states[target] = merged;
                work.Push(target);
            }
        }
        Reach(code[0], []);
        foreach (ExceptionHandler handler in _method.Body.ExceptionHandlers)
        {
            bool isGiven = handler.HandlerType is ExceptionHandlerType.Catch or ExceptionHandlerType.Filter;
            Reach(handler.HandlerStart, isGiven ? [null] : []);
            if (handler.FilterStart != null)
            {
                Reach(handler.FilterStart, [null]);
            }
        }
        while (work.Count > 0)
        {
            Instruction one = work.Pop();
            Operand?[] after = Step(one, states[one], isMarking: false);
            foreach (var (target, _) in Successors(one))
            {
                Reach(target, after);
            }
        }
        foreach (Instruction one in code)
        {
            SequencePoint? point = _method.DebugInformation.GetSequencePoint(one);
            if (point is { IsHidden: false })
            {
                _line = point.StartLine;
            }
            if (!states.TryGetValue(one, out Operand?[]? before))
            {
                continue;
            }
            Operand?[] after = Step(one, before, isMarking: true);
            foreach (var (target, isJump) in Successors(one))
            {
                // A value that goes into a branch that others join is used there.
                Operand?[] there = states[target];
                for (int at = 0; at < Math.Min(after.Length, there.Length); at++)
                {
                    if (there[at] == null)
                    {
                        Use(isJump ? (one, false) : (one, true), after[at]);
                    }
                }
            }
        }
    }

    private static IEnumerable<(Instruction Target, bool IsJump)> Successors(Instruction one)
    {
        switch (one.OpCode.FlowControl)
        {
            case FlowControl.Branch:
                yield return ((Instruction)one.Operand, true);
                yield break;
            case FlowControl.Return or FlowControl.Throw:
                yield break;
            case FlowControl.Cond_Branch:
                foreach (Instruction target in one.Operand as Instruction[] ?? [(Instruction)one.Operand])
                {
                    yield return (target, true);
                }
                break;
        }
        if (one.Next != null)
        {
            yield return (one.Next, false);
        }
    }

    /// <summary>Whether a compiler has just copied what this instruction takes.</summary>
    private static bool FollowsDup(Instruction one) => one.Previous?.OpCode.Code == Code.Dup;

    /// <summary>The stack after one instruction.</summary>
    private Operand?[] Step(Instruction one, Operand?[] before, bool isMarking)
    {
        var stack = new List<Operand?>(before);
        Operand? Pop()
        {
            Operand? top = stack.Count > 0 ? stack[^1] : null;
            if (stack.Count > 0)
            {
                stack.RemoveAt(stack.Count - 1);
            }
            return top;
        }
        void Used(Operand? value)
        {
            if (isMarking)
            {
                Use((one, false), value);
            }
        }
        void Reached(Operand? value, int how)
        {
            if (isMarking && value != null)
            {
                Add((one, false), value, how);
            }
        }
        Code code = one.OpCode.Code;
        switch (code)
        {
            case Code.Ldarg or Code.Ldarga:
                var parameter = (ParameterDefinition)one.Operand;
                int position = Position(parameter);
                stack.Add(_assigned.Contains(position) ? null : new Operand(position, "", code == Code.Ldarga));
                break;
            case Code.Ldfld or Code.Ldflda:
                var field = (FieldReference)one.Operand;
                Operand? holder = Pop();
                if (holder != null)
                {
                    stack.Add(holder.Member(NameOf(field), code == Code.Ldflda, FollowsDup(one)));
                }
                else
                {
                    stack.Add(Resolve(field) is { } known && _hoisted.TryGetValue(known, out Operand? kept) ? kept : null);
                }
                break;
            case Code.Stfld:
                Operand? stored = Pop();
                Operand? owner = Pop();
                var written = (FieldReference)one.Operand;
                if (owner == null && stored is { Path.Length: 0 } && Resolve(written) is { } captured
                    && captured.DeclaringType.Name.StartsWith('<'))
                {
                    _hoisted[captured] = stored;
                    break;
                }
                Used(stored);
                Reached(owner?.Member(NameOf(written), false, false), Write);
                break;
            case Code.Ldelem_Any or Code.Ldelem_I or Code.Ldelem_I1 or Code.Ldelem_I2 or Code.Ldelem_I4
                or Code.Ldelem_I8 or Code.Ldelem_R4 or Code.Ldelem_R8 or Code.Ldelem_Ref or Code.Ldelem_U1
                or Code.Ldelem_U2 or Code.Ldelem_U4 or Code.Ldelema:
                Used(Pop());
                stack.Add(Pop()?.Element(code == Code.Ldelema, FollowsDup(one)));
                break;
            case Code.Stelem_Any or Code.Stelem_I or Code.Stelem_I1 or Code.Stelem_I2 or Code.Stelem_I4
                or Code.Stelem_I8 or Code.Stelem_R4 or Code.Stelem_R8 or Code.Stelem_Ref:
                Used(Pop());
                Used(Pop());
                Reached(Pop()?.Element(false, false), Write);
                break;
            case Code.Ldobj or Code.Ldind_I or Code.Ldind_I1 or Code.Ldind_I2 or Code.Ldind_I4 or Code.Ldind_I8
                or Code.Ldind_R4 or Code.Ldind_R8 or Code.Ldind_Ref or Code.Ldind_U1 or Code.Ldind_U2
                or Code.Ldind_U4:
                Operand? read = Pop();
                stack.Add(read == null ? null
                    : read with { IsAddress = false, IsCompound = read.IsCompound || FollowsDup(one) });
                break;
            case Code.Stobj or Code.Stind_I or Code.Stind_I1 or Code.Stind_I2 or Code.Stind_I4 or Code.Stind_I8
                or Code.Stind_R4 or Code.Stind_R8 or Code.Stind_Ref:
                Used(Pop());
                Operand? target = Pop();
                if (target is { Path.Length: > 0 })
                {
                    Reached(target, Write);
                }
                break;
            case Code.Initobj:
                Reached(Pop() is { Path.Length: > 0 } cleared ? cleared : null, Write);
                break;
            case Code.Castclass or Code.Unbox or Code.Unbox_Any or Code.Box:
                break;
            case Code.Dup:
                stack.Add(stack.Count > 0 ? stack[^1] : null);
                break;
            case Code.Pop:
                Pop();
                break;
            case Code.Brtrue or Code.Brfalse:
                // `a?.B` compares a copy with null and goes on with the value itself.
                Operand? tested = Pop();
                if (!FollowsDup(one))
                {
                    Used(tested);
                }
                break;
            case Code.Call or Code.Callvirt or Code.Newobj:
                Invocation(one, stack, Pop, Used, Reached);
                break;
            case Code.Ret:
                while (stack.Count > 0)
                {
                    Used(Pop());
                }
                break;
            case Code.Leave:
                stack.Clear();
                break;
            default:
                for (int count = Count(one.OpCode.StackBehaviourPop); count > 0; count--)
                {
                    Used(Pop());
                }
                for (int count = Count(one.OpCode.StackBehaviourPush); count > 0; count--)
                {
                    stack.Add(null);
                }
                break;
        }
        return [.. stack];
    }

    private void Invocation(Instruction one, List<Operand?> stack, Func<Operand?> pop, Action<Operand?> used,
        Action<Operand?, int> reached)
    {
        var called = (MethodReference)one.Operand;
        bool isNew = one.OpCode.Code == Code.Newobj;
        var arguments = new Operand?[called.Parameters.Count];
        for (int at = arguments.Length - 1; at >= 0; at--)
        {
            arguments[at] = pop();
        }
        Operand? receiver = called.HasThis && !isNew ? pop() : null;
        var (kind, name) = Classify(called);
        Operand? result = null;
        void Pass(int from)
        {
            for (int at = from; at < arguments.Length; at++)
            {
                TypeReference type = called.Parameters[at].ParameterType;
                // `ref` and `out` may write; `in` cannot.
                if (arguments[at] is { IsAddress: true, Path.Length: > 0 } address && type.IsByReference
                    && !called.Parameters[at].IsIn)
                {
                    reached(address, Write);
                }
                else
                {
                    used(arguments[at]);
                }
            }
        }
        switch (kind)
        {
            case Kind.Getter:
                result = receiver?.Member(name, false, FollowsDup(one));
                break;
            case Kind.Setter:
                Pass(0);
                reached(receiver?.Member(name, false, false), Write);
                break;
            case Kind.Indexer:
                Pass(0);
                result = receiver?.Element(false, FollowsDup(one));
                break;
            case Kind.IndexSetter:
                Pass(0);
                reached(receiver?.Element(false, false), Write);
                break;
            case Kind.Extension when arguments.Length > 0:
                reached(arguments[0], Call);
                Pass(1);
                break;
            default:
                // `foreach` reads what it goes through.
                if (called.Name == "GetEnumerator" && arguments.Length == 0)
                {
                    used(receiver);
                }
                else
                {
                    reached(receiver, Call);
                }
                Pass(0);
                break;
        }
        if (isNew || called.ReturnType.MetadataType != MetadataType.Void)
        {
            stack.Add(result);
        }
    }

    /// <summary>What source code shows where the compiled code calls a method.</summary>
    private static (Kind, string) Classify(MethodReference called)
    {
        if (called.DeclaringType is ArrayType)
        {
            return called.Name switch
            {
                "Get" or "Address" => (Kind.Indexer, ""),
                "Set" => (Kind.IndexSetter, ""),
                _ => (Kind.Other, ""),
            };
        }
        MethodDefinition? method;
        try
        {
            method = called.Resolve();
        }
        catch (AssemblyResolutionException)
        {
            return (Kind.Other, "");
        }
        if (method == null)
        {
            return (Kind.Other, "");
        }
        if (method.IsStatic)
        {
            return method.CustomAttributes.Any(one => one.AttributeType.Name == "ExtensionAttribute")
                ? (Kind.Extension, "") : (Kind.Other, "");
        }
        if ((method.IsGetter || method.IsSetter) && method.Parameters.Count > (method.IsSetter ? 1 : 0))
        {
            return (method.IsGetter ? Kind.Indexer : Kind.IndexSetter, "");
        }
        // Only a property without its own code is a field.
        if ((method.IsGetter || method.IsSetter)
            && method.CustomAttributes.Any(one => one.AttributeType.Name == "CompilerGeneratedAttribute"))
        {
            return (method.IsGetter ? Kind.Getter : Kind.Setter, method.Name[4..]);
        }
        return (Kind.Other, "");
    }

    private static FieldDefinition? Resolve(FieldReference field)
    {
        try
        {
            return field.Resolve();
        }
        catch (AssemblyResolutionException)
        {
            return null;
        }
    }

    /// <summary>The field behind a property carries the name of the property.</summary>
    private static string NameOf(FieldReference field)
    {
        string name = field.Name;
        int end = name.IndexOf('>');
        return name.StartsWith('<') && end > 1 ? name[1..end] : name;
    }

    private static int Count(StackBehaviour behaviour) => behaviour switch
    {
        StackBehaviour.Pop0 or StackBehaviour.Push0 or StackBehaviour.Varpop or StackBehaviour.Varpush => 0,
        StackBehaviour.Pop1 or StackBehaviour.Popi or StackBehaviour.Popref or StackBehaviour.Push1
            or StackBehaviour.Pushi or StackBehaviour.Pushi8 or StackBehaviour.Pushr4 or StackBehaviour.Pushr8
            or StackBehaviour.Pushref => 1,
        StackBehaviour.Popi_popi_popi or StackBehaviour.Popref_popi_popi or StackBehaviour.Popref_popi_popi8
            or StackBehaviour.Popref_popi_popr4 or StackBehaviour.Popref_popi_popr8
            or StackBehaviour.Popref_popi_popref => 3,
        _ => 2,
    };

    /// <summary>The value is read, or passed on whole when it is the argument itself.</summary>
    private void Use((Instruction At, bool IsAfter) where, Operand? value)
    {
        if (value is { IsCompound: false })
        {
            Add(where, value, null);
        }
    }

    private void Add((Instruction At, bool IsAfter) where, Operand value, int? how)
    {
        int argument = -1;
        string? path = null;
        foreach (var (position, prefix, at) in _tracked)
        {
            if (position != value.Position)
            {
                continue;
            }
            string? rest = prefix.Length == 0 ? value.Path
                : value.Path == prefix ? ""
                : value.Path.StartsWith(prefix + ".", StringComparison.Ordinal) ? value.Path[(prefix.Length + 1)..]
                : value.Path.StartsWith(prefix + "[", StringComparison.Ordinal) ? value.Path[prefix.Length..]
                : null;
            // The longest tracked path says whose field it is.
            if (rest != null && (path == null || rest.Length < path.Length))
            {
                argument = at;
                path = rest;
            }
        }
        if (path == null || Sites.Count >= MaxSites)
        {
            return;
        }
        _marks.Add((where.At, where.IsAfter, Sites.Count));
        Sites.Add(new Site(argument, path, how ?? (path.Length == 0 ? Call : Read), _line));
    }

    private void Insert(Func<int, Instruction[]> touch)
    {
        ILProcessor il = _method.Body.GetILProcessor();
        // First those behind an instruction, while each instruction is still what it was.
        foreach (var group in _marks.Where(mark => mark.IsAfter).GroupBy(mark => mark.At))
        {
            Instruction at = group.Key;
            foreach (Instruction added in group.SelectMany(mark => touch(mark.Site)))
            {
                il.InsertAfter(at, added);
                at = added;
            }
        }
        foreach (var group in _marks.Where(mark => !mark.IsAfter).GroupBy(mark => mark.At))
        {
            Instruction at = group.Key;
            while (at.Previous?.OpCode.OpCodeType == OpCodeType.Prefix)
            {
                at = at.Previous;
            }
            // Jumps and handlers that name this instruction must run the marks too, so it becomes
            // the first of them and a copy of it follows them.
            Instruction[] added = group.SelectMany(mark => touch(mark.Site)).ToArray();
            Instruction original = il.Create(OpCodes.Nop);
            original.OpCode = at.OpCode;
            original.Operand = at.Operand;
            at.OpCode = added[0].OpCode;
            at.Operand = added[0].Operand;
            Instruction last = at;
            foreach (Instruction one in added.Skip(1).Append(original))
            {
                il.InsertAfter(last, one);
                last = one;
            }
        }
    }
}
