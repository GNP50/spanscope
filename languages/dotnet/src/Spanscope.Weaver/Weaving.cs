using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using Mono.Cecil;
using Mono.Cecil.Cil;
using Mono.Cecil.Rocks;

namespace GNP50.Spanscope.Weaver;

/// <summary>
/// Puts calls of <c>GNP50.Spanscope.Weaving.Hooks</c> into the methods of one assembly. The
/// bodies stay where they are, so stack traces, breakpoints, and metadata do not change.
/// </summary>
internal sealed class Weaving
{
    private const string Mark = "GNP50.Spanscope.TraceAttribute";
    private const string Done = "<SpanscopeSites>";
    private const string Host = "<>__spanscope";

    private enum Machine { None, Async, Iterator, AsyncIterator }

    private readonly string _path;
    private readonly bool _isAutomatic;
    private readonly DefaultAssemblyResolver _resolver = new();
    private readonly string? _library;
    private ModuleDefinition _module = null!;
    private TypeDefinition _hooks = null!;
    private TypeReference _scope = null!;
    private MethodReference _newPlace = null!;
    private TypeReference _place = null!;
    private TypeDefinition _placeType = null!;
    private TypeDefinition? _sites;
    private ILProcessor _cctor = null!;
    private int _errors;

    public Weaving(string path, string[] references, bool isAutomatic)
    {
        _path = path;
        _isAutomatic = isAutomatic;
        _resolver.AddSearchDirectory(Path.GetDirectoryName(path)!);
        foreach (string folder in references.Select(one => Path.GetDirectoryName(one)!).Distinct())
        {
            _resolver.AddSearchDirectory(folder);
        }
        _library = references.FirstOrDefault(one => Path.GetFileName(one) == "Spanscope.dll")
            ?? Path.Combine(Path.GetDirectoryName(path)!, "Spanscope.dll");
    }

    public bool Run()
    {
        bool hasSymbols = File.Exists(Path.ChangeExtension(_path, ".pdb"));
        var bytes = new MemoryStream(File.ReadAllBytes(_path));
        var parameters = new ReaderParameters { AssemblyResolver = _resolver };
        if (hasSymbols)
        {
            parameters.ReadSymbols = true;
            parameters.SymbolStream = new MemoryStream(File.ReadAllBytes(Path.ChangeExtension(_path, ".pdb")));
        }
        using var module = ModuleDefinition.ReadModule(bytes, parameters);
        _module = module;
        if (module.Types.Any(type => type.Name == Done) || module.Assembly.Name.Name == "Spanscope")
        {
            return true;
        }
        // The compiler leaves out a reference that the code does not use.
        bool isReferenced = module.AssemblyReferences.Any(one => one.Name == "Spanscope");
        if (!_isAutomatic && !isReferenced)
        {
            return true;
        }
        if (!File.Exists(_library))
        {
            Console.Error.WriteLine($"{_path} : error SPANSCOPE001: Spanscope.dll was not found");
            return false;
        }
        using var library = ModuleDefinition.ReadModule(_library, new ReaderParameters { AssemblyResolver = _resolver });
        Import(library);

        var methods = module.GetTypes().SelectMany(type => type.Methods).Where(method => method.HasBody).ToList();
        var woven = new HashSet<TypeDefinition>();
        foreach (MethodDefinition method in methods)
        {
            (Machine machine, TypeDefinition? states) = StateMachine(method);
            CustomAttribute? mark = method.CustomAttributes.FirstOrDefault(one => one.AttributeType.FullName == Mark);
            if (mark == null && !(_isAutomatic && IsWorthMeasuring(method, states)))
            {
                continue;
            }
            if (method.IsConstructor || method.ImplAttributes.HasFlag(MethodImplAttributes.InternalCall))
            {
                Error(method, "constructors cannot be marked");
                continue;
            }
            FieldDefinition place = Place(method, states);
            switch (machine)
            {
                case Machine.Iterator or Machine.AsyncIterator:
                    if (mark != null && NeedsArguments(mark))
                    {
                        Error(method, "Size, MemoProbe, Key, Flow, Reads, Writes, and Track need a method that is "
                            + "not an iterator; use them on the methods it calls");
                    }
                    else if (woven.Add(states!))
                    {
                        WeaveIterator(states!, machine, place);
                    }
                    break;
                case Machine.Async:
                    Wrap(method, place, mark, isAsync: true);
                    if (woven.Add(states!))
                    {
                        WeaveAsync(states!, mark != null && NeedsResult(mark));
                    }
                    break;
                default:
                    Wrap(method, place, mark, isAsync: IsTask(method.ReturnType));
                    break;
            }
        }
        // Helpers without a mark: a marked function goes on while they do.
        foreach (MethodDefinition method in methods)
        {
            (Machine machine, TypeDefinition? states) = StateMachine(method);
            if (machine is Machine.Async or Machine.AsyncIterator && !woven.Contains(states!)
                && !method.CustomAttributes.Any(one => one.AttributeType.FullName == Mark))
            {
                woven.Add(states!);
                if (machine == Machine.Async)
                {
                    WeaveAsync(states!, needsResult: false);
                }
                else
                {
                    WeaveIterator(states!, machine, place: null);
                }
            }
        }
        if (_errors > 0)
        {
            return false;
        }
        if (woven.Count == 0 && _sites == null)
        {
            return true;
        }
        Sites();
        _cctor.Emit(OpCodes.Ret);
        NameMainThread(module);
        var writer = new WriterParameters { WriteSymbols = hasSymbols };
        var written = new MemoryStream();
        var symbols = new MemoryStream();
        if (hasSymbols)
        {
            writer.SymbolStream = symbols;
            writer.SymbolWriterProvider = new PortablePdbWriterProvider();
        }
        module.Write(written, writer);
        File.WriteAllBytes(_path, written.ToArray());
        if (hasSymbols && symbols.Length > 0)
        {
            File.WriteAllBytes(Path.ChangeExtension(_path, ".pdb"), symbols.ToArray());
        }
        return true;
    }

    /// <summary>The thread of the entry point is "main", whatever number the runtime gave it.</summary>
    private void NameMainThread(ModuleDefinition module)
    {
        MethodBody? body = module.EntryPoint?.Body;
        if (body != null)
        {
            body.GetILProcessor().InsertBefore(body.Instructions[0], Instruction.Create(OpCodes.Call, Hook("Entry")));
        }
    }

    private void Error(MethodDefinition method, string message)
    {
        _errors++;
        SequencePoint? point = method.DebugInformation.SequencePoints.FirstOrDefault(one => !one.IsHidden);
        string where = point == null ? _path : $"{point.Document.Url}({point.StartLine})";
        Console.Error.WriteLine($"{where} : error SPANSCOPE002: [Trace] on {method.DeclaringType.Name}.{method.Name}: {message}");
    }

    private void Import(ModuleDefinition library)
    {
        _hooks = library.GetType("GNP50.Spanscope.Weaving.Hooks");
        TypeDefinition place = library.GetType("GNP50.Spanscope.Weaving.Place");
        _placeType = place;
        _place = _module.ImportReference(place);
        _newPlace = _module.ImportReference(place.GetConstructors().First(one => !one.IsStatic));
        _scope = _module.ImportReference(library.GetType("GNP50.Spanscope.Weaving.Scope"));
    }

    private MethodReference Hook(string name) => _module.ImportReference(_hooks.Methods.Single(one => one.Name == name && one.IsPublic));

    private FieldReference Unreadable() => _module.ImportReference(_hooks.Fields.Single(one => one.Name == "Unreadable"));

    private static (Machine, TypeDefinition?) StateMachine(MethodDefinition method)
    {
        foreach (CustomAttribute attribute in method.CustomAttributes)
        {
            Machine kind = attribute.AttributeType.Name switch
            {
                "AsyncStateMachineAttribute" => Machine.Async,
                "IteratorStateMachineAttribute" => Machine.Iterator,
                "AsyncIteratorStateMachineAttribute" => Machine.AsyncIterator,
                _ => Machine.None,
            };
            if (kind != Machine.None && attribute.ConstructorArguments[0].Value is TypeReference type)
            {
                return (kind, type.Resolve());
            }
        }
        return (Machine.None, null);
    }

    private static bool IsTask(TypeReference type) =>
        type.Namespace == "System.Threading.Tasks" && (type.Name == "Task" || type.Name == "Task`1");

    private static bool NeedsArguments(CustomAttribute mark) => mark.Properties.Any(one => one.Name switch
    {
        "Size" or "Key" or "Reads" or "Writes" or "Track" => one.Argument.Value != null,
        "MemoProbe" or "Flow" => one.Argument.Value is true,
        _ => false,
    });

    private static bool NeedsResult(CustomAttribute mark) => mark.Properties.Any(one => one.Name switch
    {
        "Reads" or "Writes" => one.Argument.Value != null,
        "ProbeResult" or "Flow" => one.Argument.Value is true,
        _ => false,
    });

    /// <summary>For the automatic mode: a method of the program that calls something or loops.</summary>
    private static bool IsWorthMeasuring(MethodDefinition method, TypeDefinition? states)
    {
        if (method.IsConstructor || method.IsGetter || method.IsSetter || method.IsAddOn || method.IsRemoveOn
            || method.Name.Contains("b__") || (method.Name.StartsWith('<') && !method.Name.Contains("g__") && !method.Name.EndsWith('$')))
        {
            return false;
        }
        for (TypeDefinition? type = method.DeclaringType; type != null; type = type.DeclaringType)
        {
            if (type.Name.StartsWith('<') || type.CustomAttributes.Any(IsGenerated))
            {
                return false;
            }
        }
        if (method.CustomAttributes.Any(IsGenerated) && !method.Name.Contains("g__"))
        {
            return false;
        }
        MethodDefinition body = states?.Methods.FirstOrDefault(one => one.Name == "MoveNext") ?? method;
        return body.Body.Instructions.Any(one => one.OpCode.FlowControl == FlowControl.Call && one.OpCode != OpCodes.Newobj
            || one.Operand is Instruction target && target.Offset < one.Offset);

        static bool IsGenerated(CustomAttribute one) => one.AttributeType.Name == "CompilerGeneratedAttribute";
    }

    private static string NameOf(MethodDefinition method)
    {
        string name = method.Name;
        // A local function is called `<Outer>g__name|0_0`.
        int local = name.IndexOf("g__", StringComparison.Ordinal);
        if (name.StartsWith('<') && local >= 0)
        {
            name = name[(local + 3)..];
            int end = name.IndexOf('|');
            name = end < 0 ? name : name[..end];
        }
        // A lambda is called `<Outer>b__0_2`: the method that holds it, and which of its lambdas.
        int lambda = name.IndexOf(">b__", StringComparison.Ordinal);
        if (name.StartsWith('<') && lambda >= 0)
        {
            string outer = name[..lambda].TrimStart('<');
            int end = outer.IndexOf('>');
            outer = end < 0 ? outer : outer[..end];
            name = $"{outer}.lambda{name[(name.LastIndexOf('_') + 1)..]}";
        }
        // What a lambda or local function captures lives in a type of the compiler.
        TypeDefinition holder = method.DeclaringType;
        while (holder.Name.StartsWith('<') && holder.DeclaringType != null)
        {
            holder = holder.DeclaringType;
        }
        string type = holder.Name;
        int tick = type.IndexOf('`');
        type = tick < 0 ? type : type[..tick];
        return $"{type}.{name}";
    }

    private void Sites()
    {
        if (_sites != null)
        {
            return;
        }
        _sites = new TypeDefinition("", Done, TypeAttributes.NotPublic | TypeAttributes.Abstract
            | TypeAttributes.Sealed | TypeAttributes.Class, _module.TypeSystem.Object);
        var cctor = new MethodDefinition(".cctor", MethodAttributes.Private | MethodAttributes.Static
            | MethodAttributes.HideBySig | MethodAttributes.SpecialName | MethodAttributes.RTSpecialName,
            _module.TypeSystem.Void);
        _sites.Methods.Add(cctor);
        _module.Types.Add(_sites);
        _cctor = cctor.Body.GetILProcessor();
    }

    private FieldDefinition Place(MethodDefinition method, TypeDefinition? states)
    {
        Sites();
        MethodDefinition body = states?.Methods.FirstOrDefault(one => one.Name == "MoveNext") ?? method;
        SequencePoint? point = body.DebugInformation.SequencePoints.FirstOrDefault(one => !one.IsHidden);
        var field = new FieldDefinition($"p{_sites!.Fields.Count}", FieldAttributes.Assembly | FieldAttributes.Static, _place);
        _sites.Fields.Add(field);
        _cctor.Emit(OpCodes.Ldstr, NameOf(method));
        _cctor.Emit(OpCodes.Ldstr, point?.Document.Url ?? "");
        _cctor.Emit(OpCodes.Ldc_I4, point?.StartLine ?? 0);
        _cctor.Emit(OpCodes.Ldtoken, method);
        _cctor.Emit(OpCodes.Ldtoken, method.DeclaringType);
        _cctor.Emit(OpCodes.Newobj, _newPlace);
        _cctor.Emit(OpCodes.Stsfld, field);
        return field;
    }

    private static bool IsByRefLike(TypeReference type) =>
        type.IsPointer || type.IsFunctionPointer
        || (!type.IsGenericParameter && !type.IsArray && type.Resolve() is { IsValueType: true } definition
            && definition.CustomAttributes.Any(one => one.AttributeType.Name == "IsByRefLikeAttribute"));

    /// <summary>The type as the body of the method names it, with its own type parameters.</summary>
    private static TypeReference Self(TypeDefinition type)
    {
        if (!type.HasGenericParameters)
        {
            return type;
        }
        var instance = new GenericInstanceType(type);
        foreach (GenericParameter parameter in type.GenericParameters)
        {
            instance.GenericArguments.Add(parameter);
        }
        return instance;
    }

    /// <summary>Stores the object or a parameter into the array of values.</summary>
    private void Store(List<Instruction> code, ILProcessor il, VariableDefinition values, int at,
        TypeReference type, Instruction load)
    {
        code.Add(il.Create(OpCodes.Ldloc, values));
        code.Add(il.Create(OpCodes.Ldc_I4, at));
        bool isReference = type.IsByReference;
        TypeReference element = isReference ? ((ByReferenceType)type).ElementType : type;
        if (IsByRefLike(element))
        {
            code.Add(il.Create(OpCodes.Ldsfld, Unreadable()));
        }
        else
        {
            code.Add(load);
            if (isReference)
            {
                code.Add(il.Create(OpCodes.Ldobj, element));
            }
            if (element.IsValueType || element.IsGenericParameter)
            {
                code.Add(il.Create(OpCodes.Box, element));
            }
        }
        code.Add(il.Create(OpCodes.Stelem_Ref));
    }

    /// <summary>Puts a call before and after a method, and around its exceptions.</summary>
    private void Wrap(MethodDefinition method, FieldDefinition place, CustomAttribute? mark, bool isAsync)
    {
        MethodBody body = method.Body;
        body.SimplifyMacros();
        ILProcessor il = body.GetILProcessor();
        var scope = new VariableDefinition(_scope);
        body.Variables.Add(scope);
        body.InitLocals = true;
        // The body of an asynchronous method or iterator is elsewhere, and is not followed.
        if (mark != null && StateMachine(method).Item1 == Machine.None)
        {
            MarkAccesses(method, mark, place, scope);
        }
        bool isVoid = method.ReturnType.FullName == "System.Void";
        var result = isVoid ? null : new VariableDefinition(method.ReturnType);
        if (result != null)
        {
            body.Variables.Add(result);
        }

        var prefix = new List<Instruction>();
        VariableDefinition? values = null;
        var again = new List<Instruction>();
        if (mark != null && NeedsArguments(mark))
        {
            values = new VariableDefinition(_module.ImportReference(new ArrayType(_module.TypeSystem.Object)));
            body.Variables.Add(values);
            prefix.Add(il.Create(OpCodes.Call, Hook("Hold")));
            prefix.Add(il.Create(OpCodes.Ldc_I4, method.Parameters.Count + 1));
            prefix.Add(il.Create(OpCodes.Newarr, _module.TypeSystem.Object));
            prefix.Add(il.Create(OpCodes.Stloc, values));
            if (method.HasThis)
            {
                TypeReference self = Self(method.DeclaringType);
                if (method.DeclaringType.IsValueType)
                {
                    Store(prefix, il, values, 0, new ByReferenceType(self), il.Create(OpCodes.Ldarg, body.ThisParameter));
                }
                else
                {
                    Store(prefix, il, values, 0, self, il.Create(OpCodes.Ldarg, body.ThisParameter));
                }
            }
            foreach (ParameterDefinition parameter in method.Parameters)
            {
                Store(prefix, il, values, parameter.Index + 1, parameter.ParameterType, il.Create(OpCodes.Ldarg, parameter));
                if (parameter.ParameterType.IsByReference && !isAsync)
                {
                    Store(again, il, values, parameter.Index + 1, parameter.ParameterType, il.Create(OpCodes.Ldarg, parameter));
                }
            }
        }
        prefix.Add(il.Create(OpCodes.Ldloca, scope));
        prefix.Add(il.Create(OpCodes.Ldsfld, place));
        prefix.Add(values == null ? il.Create(OpCodes.Ldnull) : il.Create(OpCodes.Ldloc, values));
        prefix.Add(il.Create(OpCodes.Call, Hook(isAsync ? "EnterAsync" : "Enter")));
        if (values != null)
        {
            prefix.Add(il.Create(OpCodes.Call, Hook("Release")));
        }

        Instruction first = body.Instructions[0];
        var after = new List<Instruction>(again);
        bool hasResult = !isAsync && mark != null && NeedsResult(mark) && result != null
            && !method.ReturnType.IsByReference && !IsByRefLike(method.ReturnType);
        bool isBoxing = again.Count > 0 || hasResult;
        if (isBoxing)
        {
            after.Insert(0, il.Create(OpCodes.Call, Hook("Hold")));
        }
        if (hasResult)
        {
            after.Add(il.Create(OpCodes.Ldloca, scope));
            after.Add(il.Create(OpCodes.Ldloc, result));
            if (method.ReturnType.IsValueType || method.ReturnType.IsGenericParameter)
            {
                after.Add(il.Create(OpCodes.Box, method.ReturnType));
            }
            after.Add(il.Create(OpCodes.Call, Hook("Result")));
        }
        if (isBoxing)
        {
            after.Add(il.Create(OpCodes.Call, Hook("Release")));
        }
        Instruction end = result == null ? il.Create(OpCodes.Ret) : il.Create(OpCodes.Ldloc, result);
        after.Add(il.Create(OpCodes.Leave, end));
        Instruction done = after[0];

        foreach (Instruction instruction in body.Instructions.ToList())
        {
            if (instruction.OpCode != OpCodes.Ret)
            {
                continue;
            }
            // The instruction stays, as others may jump to it.
            if (result == null)
            {
                instruction.OpCode = OpCodes.Br;
                instruction.Operand = done;
            }
            else
            {
                instruction.OpCode = OpCodes.Stloc;
                instruction.Operand = result;
                il.InsertAfter(instruction, il.Create(OpCodes.Br, done));
            }
        }
        Close(body, done);
        foreach (Instruction instruction in after)
        {
            il.Append(instruction);
        }

        Instruction caught = il.Create(OpCodes.Pop);
        il.Append(caught);
        il.Append(il.Create(OpCodes.Ldloca, scope));
        il.Append(il.Create(OpCodes.Call, Hook("Fail")));
        il.Append(il.Create(OpCodes.Rethrow));
        Instruction finallyStart = il.Create(OpCodes.Ldloca, scope);
        il.Append(finallyStart);
        // A task that is a value is boxed to hand it over.
        bool isBoxedTask = isAsync && result != null
            && (method.ReturnType.IsValueType || method.ReturnType.IsGenericParameter);
        if (isBoxedTask)
        {
            il.Append(il.Create(OpCodes.Call, Hook("Hold")));
        }
        if (isAsync)
        {
            il.Append(result == null ? il.Create(OpCodes.Ldnull) : il.Create(OpCodes.Ldloc, result));
            if (isBoxedTask)
            {
                il.Append(il.Create(OpCodes.Box, method.ReturnType));
            }
        }
        il.Append(il.Create(OpCodes.Call, Hook(isAsync ? "ExitAsync" : "Exit")));
        if (isBoxedTask)
        {
            il.Append(il.Create(OpCodes.Call, Hook("Release")));
        }
        il.Append(il.Create(OpCodes.Endfinally));
        il.Append(end);
        if (result != null)
        {
            il.Append(il.Create(OpCodes.Ret));
        }
        foreach (Instruction instruction in prefix)
        {
            il.InsertBefore(first, instruction);
        }
        body.ExceptionHandlers.Add(new ExceptionHandler(ExceptionHandlerType.Catch)
        {
            CatchType = _module.TypeSystem.Object,
            TryStart = first,
            TryEnd = caught,
            HandlerStart = caught,
            HandlerEnd = finallyStart,
        });
        body.ExceptionHandlers.Add(new ExceptionHandler(ExceptionHandlerType.Finally)
        {
            TryStart = first,
            TryEnd = finallyStart,
            HandlerStart = finallyStart,
            HandlerEnd = end,
        });
        body.OptimizeMacros();
    }

    /// <summary>Counts where the tracked arguments are read and written.</summary>
    private void MarkAccesses(MethodDefinition method, CustomAttribute mark, FieldDefinition place,
        VariableDefinition scope)
    {
        var tracked = mark.Properties.FirstOrDefault(one => one.Name == "Track").Argument.Value
            as CustomAttributeArgument[];
        if (tracked == null)
        {
            return;
        }
        ILProcessor il = method.Body.GetILProcessor();
        List<Accesses.Site> sites = Accesses.Mark(method, tracked.Select(one => (string)one.Value).ToArray(), site =>
        [
            il.Create(OpCodes.Ldc_I4, site),
            il.Create(OpCodes.Ldloca, scope),
            il.Create(OpCodes.Call, Hook("Touch")),
        ]);
        foreach (Accesses.Site site in sites)
        {
            _cctor.Emit(OpCodes.Ldsfld, place);
            _cctor.Emit(OpCodes.Ldc_I4, site.Argument);
            _cctor.Emit(OpCodes.Ldstr, site.Path);
            _cctor.Emit(OpCodes.Ldc_I4, site.How);
            _cctor.Emit(OpCodes.Ldc_I4, site.Line);
            _cctor.Emit(OpCodes.Callvirt, _module.ImportReference(
                _placeType.Methods.Single(one => one.Name == "Access")));
        }
    }

    /// <summary>A handler that lasts to the end of the body ends where code is appended.</summary>
    private static void Close(MethodBody body, Instruction next)
    {
        foreach (ExceptionHandler handler in body.ExceptionHandlers)
        {
            handler.TryEnd ??= next;
            handler.HandlerEnd ??= next;
        }
    }

    private FieldReference HostField(TypeDefinition states)
    {
        var field = new FieldDefinition(Host, FieldAttributes.Public, _module.TypeSystem.Object);
        states.Fields.Add(field);
        return states.HasGenericParameters ? new FieldReference(Host, field.FieldType, Self(states)) : field;
    }

    private static MethodDefinition MoveNext(TypeDefinition states) =>
        states.Methods.Single(one => one.Name == "MoveNext" || one.Name.EndsWith(".MoveNext", StringComparison.Ordinal));

    /// <summary>The steps of an asynchronous method: before it waits and before it says it is done.</summary>
    private void WeaveAsync(TypeDefinition states, bool needsResult)
    {
        MethodDefinition method = MoveNext(states);
        FieldReference host = HostField(states);
        MethodBody body = method.Body;
        body.SimplifyMacros();
        ILProcessor il = body.GetILProcessor();
        string step = body.Instructions.Any(one => one.Operand is MethodReference { Name: "AsyncSpan" } called
            && called.DeclaringType.FullName == "GNP50.Spanscope.Spanscope") ? "StepWithBlocks" : "Step";
        Transitions(body, il, host, needsResult);
        Instruction first = body.Instructions[0];
        il.InsertBefore(first, il.Create(OpCodes.Ldarg, body.ThisParameter));
        il.InsertBefore(first, il.Create(OpCodes.Ldflda, host));
        il.InsertBefore(first, il.Create(OpCodes.Call, Hook(step)));
        body.OptimizeMacros();
    }

    private void Transitions(MethodBody body, ILProcessor il, FieldReference host, bool needsResult)
    {
        foreach (Instruction instruction in body.Instructions.ToList())
        {
            if (instruction.Operand is not MethodReference called)
            {
                continue;
            }
            string owner = called.DeclaringType.Name;
            bool isBuilder = owner.Contains("MethodBuilder");
            bool isPromise = owner.StartsWith("ManualResetValueTaskSourceCore", StringComparison.Ordinal);
            var before = new List<Instruction>();
            void WithHost(string hook)
            {
                before.Add(il.Create(OpCodes.Ldarg, body.ThisParameter));
                before.Add(il.Create(OpCodes.Ldfld, host));
                before.Add(il.Create(OpCodes.Call, Hook(hook)));
            }
            if (isBuilder && called.Name is "AwaitOnCompleted" or "AwaitUnsafeOnCompleted")
            {
                WithHost("Suspend");
            }
            else if ((isBuilder || isPromise) && called.Name == "SetException")
            {
                before.Add(il.Create(OpCodes.Dup));
                WithHost("Throw");
            }
            else if (isPromise && called.Name == "SetResult")
            {
                before.Add(il.Create(OpCodes.Dup));
                WithHost("Yield");
            }
            else if (isBuilder && called.Name == "SetResult")
            {
                if (needsResult && called.Parameters.Count == 1 && called.DeclaringType is GenericInstanceType builder)
                {
                    var returned = new GenericInstanceMethod(Hook("Returned"));
                    returned.GenericArguments.Add(builder.GenericArguments[0]);
                    before.Add(il.Create(OpCodes.Dup));
                    before.Add(il.Create(OpCodes.Ldarg, body.ThisParameter));
                    before.Add(il.Create(OpCodes.Ldfld, host));
                    before.Add(il.Create(OpCodes.Call, returned));
                }
                WithHost("Complete");
            }
            foreach (Instruction added in before)
            {
                il.InsertBefore(instruction, added);
            }
        }
    }

    private void WeaveIterator(TypeDefinition states, Machine machine, FieldDefinition? place)
    {
        MethodDefinition method = MoveNext(states);
        FieldReference host = HostField(states);
        MethodBody body = method.Body;
        body.SimplifyMacros();
        ILProcessor il = body.GetILProcessor();
        bool isAsync = machine == Machine.AsyncIterator;
        if (isAsync)
        {
            Transitions(body, il, host, needsResult: false);
        }
        Instruction first = body.Instructions[0];
        var prefix = new List<Instruction>
        {
            il.Create(OpCodes.Ldarg, body.ThisParameter),
            il.Create(OpCodes.Ldflda, host),
        };
        if (place == null)
        {
            prefix.Add(il.Create(OpCodes.Call, Hook("Step")));
        }
        else
        {
            prefix.Add(il.Create(OpCodes.Ldsfld, place));
            prefix.Add(il.Create(isAsync ? OpCodes.Ldc_I4_1 : OpCodes.Ldc_I4_0));
            prefix.Add(il.Create(OpCodes.Call, Hook("StepIterator")));
        }
        if (isAsync)
        {
            foreach (Instruction instruction in prefix)
            {
                il.InsertBefore(first, instruction);
            }
            body.OptimizeMacros();
            return;
        }
        // A synchronous iterator says by what it returns whether it goes on.
        var result = new VariableDefinition(_module.TypeSystem.Boolean);
        body.Variables.Add(result);
        Instruction end = il.Create(OpCodes.Ldloc, result);
        foreach (Instruction instruction in body.Instructions.ToList())
        {
            if (instruction.OpCode == OpCodes.Ret)
            {
                instruction.OpCode = OpCodes.Stloc;
                instruction.Operand = result;
                il.InsertAfter(instruction, il.Create(OpCodes.Leave, end));
            }
        }
        Instruction caught = il.Create(OpCodes.Ldarg, body.ThisParameter);
        Close(body, caught);
        // The stack of the handler holds the exception.
        il.Append(caught);
        il.Append(il.Create(OpCodes.Ldfld, host));
        il.Append(il.Create(OpCodes.Call, Hook("Throw")));
        il.Append(il.Create(OpCodes.Rethrow));
        il.Append(end);
        il.Append(il.Create(OpCodes.Ldarg, body.ThisParameter));
        il.Append(il.Create(OpCodes.Ldfld, host));
        il.Append(il.Create(OpCodes.Call, Hook("Yield")));
        il.Append(il.Create(OpCodes.Ldloc, result));
        il.Append(il.Create(OpCodes.Ret));
        foreach (Instruction instruction in prefix)
        {
            il.InsertBefore(first, instruction);
        }
        body.ExceptionHandlers.Add(new ExceptionHandler(ExceptionHandlerType.Catch)
        {
            CatchType = _module.ImportReference(new TypeReference("System", "Exception", _module,
                _module.TypeSystem.CoreLibrary)),
            TryStart = first,
            TryEnd = caught,
            HandlerStart = caught,
            HandlerEnd = end,
        });
        body.OptimizeMacros();
        // Left early, by `break` for example.
        if (states.Methods.FirstOrDefault(one => one.Name.EndsWith(".Dispose", StringComparison.Ordinal)
            && !one.HasParameters) is { } dispose)
        {
            ILProcessor early = dispose.Body.GetILProcessor();
            Instruction start = dispose.Body.Instructions[0];
            early.InsertBefore(start, early.Create(OpCodes.Ldarg_0));
            early.InsertBefore(start, early.Create(OpCodes.Ldfld, host));
            early.InsertBefore(start, early.Create(OpCodes.Call, Hook("Complete")));
        }
    }
}
