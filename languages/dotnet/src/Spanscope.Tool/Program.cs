// `spanscope report <profile> [options]`, the options of `cargo spanscope`.
using System;
using System.Linq;
using GNP50.Spanscope;

if (args is not ["report", ..])
{
    Console.Error.WriteLine("usage: spanscope report <profile> [options]; try spanscope report --help");
    return 2;
}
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
