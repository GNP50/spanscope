description = "Find out which functions make a Java program slow, and why"

dependencies {
    // The generated code that calls the library.
    implementation(kotlin("stdlib", "2.2.21"))
    implementation("net.java.dev.jna:jna:5.19.1")
}

// Java and Kotlin call each other: the generated code is Kotlin.
publishing.publications.named<MavenPublication>("maven") { from(components["java"]) }

tasks.test { environment("SPANSCOPE_ENABLED", "0") }
