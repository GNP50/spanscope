dependencies {
    implementation(project(":spanscope-java"))
    implementation(project(":spanscope-kotlin"))
}

// For scripts/check_conformance.py, which starts the programs itself.
tasks.register("writeClassPath") {
    val path = sourceSets["main"].runtimeClasspath
    val file = layout.buildDirectory.file("classpath.txt")
    inputs.files(path)
    outputs.file(file)
    doLast { file.get().asFile.writeText(path.asPath) }
}

// Nobody else uses it.
tasks.javadoc { enabled = false }
tasks.withType<AbstractPublishToMaven>().configureEach { enabled = false }
