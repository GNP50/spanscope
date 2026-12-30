using System;

namespace GNP50.Spanscope;

/// <summary>
/// Measures each call of a method. The build of the package changes the method, so every
/// call counts, however it is made. Where a text names a value, it is a parameter or
/// <c>this</c>, and may go on to members: <c>"order"</c>, <c>"this.Rows"</c>.
/// </summary>
[AttributeUsage(AttributeTargets.Method, Inherited = false)]
public sealed class TraceAttribute : Attribute
{
    /// <summary>Each call is a run of its own, to compare with other runs.</summary>
    public bool Root { get; set; }

    /// <summary>Type and method when left out.</summary>
    public string? Name { get; set; }

    /// <summary>Texts to group functions by.</summary>
    public string[]? Tags { get; set; }

    /// <summary>The input whose size matters: a collection, a text, or a number.</summary>
    public string? Size { get; set; }

    /// <summary>Compares the arguments of all calls, to see whether a cache would help.</summary>
    public bool MemoProbe { get; set; }

    /// <summary>What the result depends on, when that is not every argument.</summary>
    public string[]? Key { get; set; }

    /// <summary>Compares the results as well.</summary>
    public bool ProbeResult { get; set; }

    /// <summary>
    /// Writes the most frequent arguments into the profile. Leave it out where they may hold
    /// passwords or personal data.
    /// </summary>
    public bool ShowArguments { get; set; }

    /// <summary>Every argument is read, and the result is new.</summary>
    public bool Flow { get; set; }

    /// <summary>Only these are read.</summary>
    public string[]? Reads { get; set; }

    /// <summary>These are changed or filled.</summary>
    public string[]? Writes { get; set; }

    /// <summary>Objects whose changes are recorded, with the fields that changed.</summary>
    public string[]? Track { get; set; }
}

/// <summary>Marks the member that tells two objects apart, for <see cref="TraceAttribute.Track"/>.</summary>
[AttributeUsage(AttributeTargets.Field | AttributeTargets.Property)]
public sealed class IdentityAttribute : Attribute;

/// <summary>Leaves a member out when an object is compared or tracked.</summary>
[AttributeUsage(AttributeTargets.Field | AttributeTargets.Property)]
public sealed class NotObservedAttribute : Attribute;
