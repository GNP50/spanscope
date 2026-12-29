using System;

namespace GNP50.Spanscope.Internal;

/// <summary>Finds what a call costs, inside of its own time and to its caller.</summary>
internal static class Calibration
{
    private const int Calls = 200;
    private const long Time = 10_000_000;

    public static void Run()
    {
        Local local = Local.Apart();
        Local? before = Local.Replace(local);
        try
        {
            long site = Collector.Site("spanscope.calibrate", "", 0, null);
            if (site < 0)
            {
                return;
            }
            long inner = long.MaxValue, outer = long.MaxValue;
            long begin = Clock.Now();
            // Most calls are inside another one, and then counting what they allocate costs more.
            long around = Tracer.Enter(local, (uint)site, false, out int outside);
            while (Clock.Now() - begin < Time)
            {
                local.Recorder.Forget();
                long start = Clock.Now();
                for (int call = 0; call < Calls; call++)
                {
                    long id = Tracer.Enter(local, (uint)site, false, out int depth);
                    Tracer.Exit(local, id, depth, false);
                }
                long total = Clock.Now() - start;
                long inside = local.Recorder.Inside();
                inner = Math.Min(inner, inside / Calls);
                outer = Math.Min(outer, (total - inside) / Calls);
            }
            Tracer.Exit(local, around, outside, false);
            Engine.Calibrate(inner, Math.Max(outer, 0));
        }
        finally
        {
            Local.Replace(before);
        }
    }
}
