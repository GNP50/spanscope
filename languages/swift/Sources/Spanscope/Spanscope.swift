@_exported import SpanscopeRuntime

/// Measures a function. One name is one function in the profile; it is `Type.function` unless
/// `name` says another one.
///
///     @Traced(root: true)
///     func run(rows: [Row]) async throws -> Report { … }
///
///     @Traced(size: { (rows: [Row]) in rows.count }, memoProbe: true)
///     func parse(_ rows: [Row]) throws -> [Item] { … }
///
/// - `root`: each call is a run of its own, to compare with other runs.
/// - `tags`: texts to group functions by.
/// - `size`: a closure with typed parameters, those of the function, that returns how large
///   the input is, to see how the time grows with it.
/// - `memoProbe`: compares the arguments of the calls, to see whether a cache would help.
///   With `probeResult` the results are compared as well, and with `showArguments` the most
///   frequent arguments are written into the profile. `memoKey` is a closure like `size` that
///   returns what to compare instead of all arguments.
/// - `flow`: every parameter is read, `inout` ones are written too, and the result is new
///   data. `reads` and `writes` name the parameters instead.
/// - `track`: names of parameters, or `self`, whose changes are recorded.
@attached(body)
public macro Traced(
    name: String? = nil, root: Bool = false, tags: [String] = [], size: Any? = nil,
    memoProbe: Bool = false, probeResult: Bool = false, showArguments: Bool = false,
    memoKey: Any? = nil, flow: Bool = false, reads: [String] = [], writes: [String] = [],
    track: [String] = []
) = #externalMacro(module: "SpanscopeMacros", type: "TracedMacro")

/// Gives a type an identity for `track` and `flow`, and leaves properties out.
///
///     @Tracked(id: "id", ignore: ["cache"])
///     final class Cart { … }
@attached(extension, conformances: SpanscopeTracked, names: named(spanscopeID), named(spanscopeIgnored))
public macro Tracked(id: String? = nil, ignore: [String] = []) =
    #externalMacro(module: "SpanscopeMacros", type: "TrackedMacro")
