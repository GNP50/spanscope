using System;
using System.Diagnostics;
using System.Linq;
using GNP50.Spanscope.Internal;

namespace GNP50.Spanscope;

/// <summary>
/// Measures the activities of an application that already has OpenTelemetry instrumentation.
/// </summary>
public static class ActivityBridge
{
    private const string Property = "spanscope";

    private sealed record Open(AsyncFrame Frame, Origin? Before);

    /// <summary>
    /// Records each activity of these sources, or of all sources without a name, as a call.
    /// One without a caller is a run. .NET does not say when an activity runs, so its time is
    /// the whole time until it stops, and it has no time of its own.
    /// </summary>
    /// <returns>What to dispose to stop listening.</returns>
    public static IDisposable Listen(params string[] sources)
    {
        var listener = new ActivityListener
        {
            ShouldListenTo = source => sources.Length == 0 || sources.Contains(source.Name),
            Sample = static (ref ActivityCreationOptions<ActivityContext> _) => ActivitySamplingResult.AllData,
            ActivityStarted = Started,
            ActivityStopped = Stopped,
        };
        ActivitySource.AddActivityListener(listener);
        return listener;
    }

    private static void Started(Activity activity)
    {
        if (!Collector.IsReady())
        {
            return;
        }
        Local local = Local.Current;
        using var held = Allocations.Hold(local);
        long site = Spanscope.SiteOf(activity.OperationName, ["activity"], activity.Source.Name, 0);
        if (site < 0)
        {
            return;
        }
        Origin? before = Tracer.Context.Value;
        AsyncFrame frame = Tracer.BeginBlock(local, (uint)site, Tracer.Innermost(local).Id == 0, isDetached: true);
        Tracer.Context.Value = frame;
        activity.SetCustomProperty(Property, new Open(frame, before));
    }

    private static void Stopped(Activity activity)
    {
        using var held = Allocations.Hold(Local.Current);
        if (activity.GetCustomProperty(Property) is Open open)
        {
            Tracer.EndBlock(Local.Current, open.Frame, activity.Status == ActivityStatusCode.Error);
            if (Tracer.Context.Value == open.Frame)
            {
                Tracer.Context.Value = open.Before;
            }
        }
    }
}
