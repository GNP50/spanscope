// swift-tools-version: 6.2
import PackageDescription

let package = Package(
    name: "conformance",
    platforms: [.macOS(.v13)],
    dependencies: [.package(path: "../../../languages/swift")],
    targets: [
        .executableTarget(
            name: "Scenarios",
            dependencies: [.product(name: "Spanscope", package: "swift")]),
    ]
)
