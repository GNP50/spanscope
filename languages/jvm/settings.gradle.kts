pluginManagement {
    repositories {
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositories { mavenCentral() }
}

rootProject.name = "spanscope"

for (name in listOf("java", "kotlin", "agent", "servlet")) {
    include("spanscope-$name")
    project(":spanscope-$name").projectDir = file(name)
}

// The scenarios that every language plays.
include("conformance")
project(":conformance").projectDir = file("../../conformance/jvm")

// The programs that the documentation shows.
include("examples")
project(":examples").projectDir = file("../../site/examples/jvm")
