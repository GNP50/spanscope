description = "Find out which functions make a Kotlin program slow, and why"

dependencies {
    api(project(":spanscope-java"))
    api(kotlin("stdlib", "2.2.21"))
    api("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.10.2")
}

publishing.publications.named<MavenPublication>("maven") { from(components["java"]) }

// Its functions are for Kotlin, whose documentation tool is another one.
tasks.javadoc { enabled = false }
