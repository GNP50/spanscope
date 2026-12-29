// Compiles the examples in the folders java and kotlin, for scripts/check_examples.py.
dependencies {
    implementation(project(":spanscope-java"))
    implementation(project(":spanscope-kotlin"))
}

sourceSets.main {
    java.setSrcDirs(listOf("../java"))
    kotlin.setSrcDirs(listOf("../kotlin"))
}

tasks.register("writeClassPath") {
    val path = sourceSets["main"].runtimeClasspath
    val file = layout.buildDirectory.file("classpath.txt")
    inputs.files(path)
    outputs.file(file)
    doLast { file.get().asFile.writeText(path.asPath) }
}

tasks.javadoc { enabled = false }
tasks.withType<AbstractPublishToMaven>().configureEach { enabled = false }
