// Changes a compiled assembly so that the calls of marked methods are measured:
// spanscope.weaver <assembly> [--references <file>] [--automatic]
using System;
using System.IO;
using System.Linq;
using GNP50.Spanscope.Weaver;

if (args.Length == 0)
{
    Console.Error.WriteLine("usage: spanscope.weaver <assembly> [--references <file>] [--automatic]");
    return 2;
}
string[] references = [];
bool isAutomatic = false;
for (int at = 1; at < args.Length; at++)
{
    if (args[at] == "--references" && at + 1 < args.Length)
    {
        references = File.ReadAllLines(args[++at]).Where(line => line.Length > 0).ToArray();
    }
    else if (args[at] == "--automatic")
    {
        isAutomatic = true;
    }
}
try
{
    var weaving = new Weaving(Path.GetFullPath(args[0]), references, isAutomatic);
    return weaving.Run() ? 0 : 1;
}
catch (Exception error)
{
    Console.Error.WriteLine($"{args[0]} : error SPANSCOPE000: {error.Message}");
    return 1;
}
