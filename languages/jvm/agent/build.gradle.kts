plugins { id("com.gradleup.shadow") }

description = "The agent and the command of spanscope for programs on the JVM, in one file"

dependencies {
    implementation(project(":spanscope-java"))
    // The program brings its own coroutines, or needs none.
    implementation(project(":spanscope-kotlin")) { exclude(group = "org.jetbrains.kotlinx") }
    implementation("org.ow2.asm:asm-commons:9.10.1")
    implementation("org.ow2.asm:asm-analysis:9.10.1")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.10.2")
    testImplementation("com.google.code.gson:gson:2.13.2")
}

tasks.shadowJar {
    archiveClassifier = ""
    relocate("org.objectweb.asm", "io.github.gnp50.spanscope.agent.asm")
    mergeServiceFiles()
    exclude("META-INF/maven/**", "META-INF/versions/*/module-info.class", "module-info.class")
    manifest {
        attributes(
            "Main-Class" to "io.github.gnp50.spanscope.agent.Main",
            "Premain-Class" to "io.github.gnp50.spanscope.agent.Agent",
            "Can-Retransform-Classes" to "true",
            "Enable-Native-Access" to "ALL-UNNAMED",
        )
    }
}
// It has nothing to call: Maven Central wants the file all the same.
tasks.javadoc { enabled = false }
tasks.jar { archiveClassifier = "plain" }
tasks.assemble { dependsOn(tasks.shadowJar) }

tasks.test {
    dependsOn(tasks.shadowJar)
    systemProperty("spanscope.agent", tasks.shadowJar.get().archiveFile.get().asFile.path)
}

publishing.publications.named<MavenPublication>("maven") {
    artifact(tasks.shadowJar)
    artifact(tasks.named("sourcesJar"))
    artifact(tasks.named("javadocJar"))
}
