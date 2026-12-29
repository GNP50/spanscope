// `spanscope report <profile> [options]`, the options of `cargo spanscope`.
using System;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using GNP50.Spanscope;

if (args is not ["report", ..])
{
    Console.Error.WriteLine("usage: spanscope report <profile> [options]; try spanscope report --help");
    return 2;
}

// The tool holds the libraries of all systems, and .NET does not choose among loose files.
// Loading one for another system or C library only fails, so each of this machine's kind is
// tried. From a source tree none is there, and the default search applies.
NativeLibrary.SetDllImportResolver(typeof(Spanscope).Assembly, (name, _, _) =>
{
    if (name != "spanscope_ffi")
    {
        return IntPtr.Zero;
    }
    var (systems, file) = OperatingSystem.IsWindows() ? (new[] { "win" }, "spanscope_ffi.dll")
        : OperatingSystem.IsMacOS() ? (new[] { "osx" }, "libspanscope_ffi.dylib")
        : (new[] { "linux", "linux-musl" }, "libspanscope_ffi.so");
    var machine = RuntimeInformation.ProcessArchitecture.ToString().ToLowerInvariant();
    foreach (var system in systems)
    {
        var path = Path.Combine(
            AppContext.BaseDirectory, "runtimes", $"{system}-{machine}", "native", file);
        if (NativeLibrary.TryLoad(path, out var library))
        {
            return library;
        }
    }
    return IntPtr.Zero;
});

try
{
    Console.WriteLine(Spanscope.Report(args.Skip(1).ToArray()));
    return 0;
}
catch (InvalidOperationException error)
{
    Console.Error.WriteLine(error.Message);
    return 1;
}
