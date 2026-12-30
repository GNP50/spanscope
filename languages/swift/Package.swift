// swift-tools-version: 6.2
import CompilerPluginSupport
import PackageDescription

// The manifest of a release stands in the root of the repository: `build_swift.py` changes
// this line for it.
let sources = "Sources"

// The engine, compiled from Rust. `scripts/build_swift.py` puts it here; a release has it
// in a file to download instead.
#if os(macOS)
let engine = Target.binaryTarget(name: "spanscope_ffiFFI", path: "artifacts/spanscope_ffiFFI.xcframework")
#else
let engine = Target.binaryTarget(name: "spanscope_ffiFFI", path: "artifacts/spanscope_ffiFFI.artifactbundle")
#endif

let package = Package(
    name: "spanscope",
    platforms: [.macOS(.v13)],
    products: [
        // `@Traced`, `@Tracked`, and everything of the runtime.
        .library(name: "Spanscope", targets: ["Spanscope"]),
        // `withSpan` and the rest without macros, which does not compile SwiftSyntax.
        .library(name: "SpanscopeRuntime", targets: ["SpanscopeRuntime"]),
        .executable(name: "spanscope-cli", targets: ["SpanscopeCLI"]),
    ],
    dependencies: [
        .package(url: "https://github.com/swiftlang/swift-syntax.git", "600.0.0"..<"605.0.0"),
    ],
    targets: [
        engine,
        .target(
            name: "SpanscopeFFI",
            dependencies: ["spanscope_ffiFFI"],
            path: "\(sources)/SpanscopeFFI",
            linkerSettings: [
                .linkedLibrary("m", .when(platforms: [.linux])),
                .linkedLibrary("dl", .when(platforms: [.linux])),
                .linkedLibrary("pthread", .when(platforms: [.linux])),
                .linkedLibrary("gcc_s", .when(platforms: [.linux])),
                .linkedLibrary("iconv", .when(platforms: [.macOS])),
            ]
        ),
        .target(
            name: "SpanscopeRuntime", dependencies: ["SpanscopeFFI"],
            path: "\(sources)/SpanscopeRuntime"),
        .macro(
            name: "SpanscopeMacros",
            dependencies: [
                .product(name: "SwiftSyntaxMacros", package: "swift-syntax"),
                .product(name: "SwiftCompilerPlugin", package: "swift-syntax"),
            ],
            path: "\(sources)/SpanscopeMacros"
        ),
        .target(
            name: "Spanscope", dependencies: ["SpanscopeRuntime", "SpanscopeMacros"],
            path: "\(sources)/Spanscope"),
        .executableTarget(
            name: "SpanscopeCLI", dependencies: ["SpanscopeRuntime"],
            path: "\(sources)/SpanscopeCLI"),
        .testTarget(name: "SpanscopeTests", dependencies: ["Spanscope"]),
        .testTarget(
            name: "SpanscopeMacroTests",
            dependencies: [
                "SpanscopeMacros",
                .product(name: "SwiftSyntaxMacrosTestSupport", package: "swift-syntax"),
            ]
        ),
    ]
)
