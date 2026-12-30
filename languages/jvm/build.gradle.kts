import org.jetbrains.kotlin.gradle.dsl.JvmTarget
import org.jetbrains.kotlin.gradle.dsl.KotlinVersion
import org.jetbrains.kotlin.gradle.tasks.KotlinCompile

plugins {
    kotlin("jvm") version "2.4.21" apply false
    id("com.gradleup.shadow") version "9.6.1" apply false
}

subprojects {
    group = "io.github.gnp50"
    version = "0.1.0"

    apply(plugin = "java-library")
    apply(plugin = "org.jetbrains.kotlin.jvm")
    apply(plugin = "maven-publish")

    extensions.configure<JavaPluginExtension> {
        withSourcesJar()
        withJavadocJar()
    }
    tasks.withType<JavaCompile>().configureEach {
        options.release = 17
        options.encoding = "UTF-8"
        // Java 17 does not know the check `this-escape`, and refuses its name.
        val escape = if (JavaVersion.current() >= JavaVersion.VERSION_21) ",-this-escape" else ""
        options.compilerArgs.addAll(listOf("-Xlint:all,-serial,-processing,-try$escape", "-Werror", "-parameters"))
    }
    tasks.withType<KotlinCompile>().configureEach {
        compilerOptions {
            jvmTarget = JvmTarget.JVM_17
            // Programs that are still on an older compiler can use the package.
            languageVersion = KotlinVersion.KOTLIN_2_2
            apiVersion = KotlinVersion.KOTLIN_2_2
            freeCompilerArgs.add("-Xjdk-release=17")
        }
    }
    tasks.withType<Javadoc>().configureEach {
        (options as StandardJavadocDocletOptions).addStringOption("Xdoclint:all,-missing", "-quiet")
        exclude("**/internal/**")
    }
    tasks.withType<Jar>().configureEach {
        from(rootDir) {
            include("LICENSE-*")
            into("META-INF")
        }
        // The jars that hold the library hold the notices of what is linked into it.
        from(rootDir.resolve("../..")) {
            include("THIRD-PARTY-NOTICES*.md")
            into("META-INF")
        }
    }

    dependencies {
        "testImplementation"("org.junit.jupiter:junit-jupiter:6.1.3")
        "testRuntimeOnly"("org.junit.platform:junit-platform-launcher:6.1.3")
    }
    tasks.withType<Test>().configureEach {
        useJUnitPlatform()
        jvmArgs("--enable-native-access=ALL-UNNAMED")
        testLogging {
            events("failed", "skipped")
            exceptionFormat = org.gradle.api.tasks.testing.logging.TestExceptionFormat.FULL
        }
    }

    extensions.configure<PublishingExtension> {
        repositories {
            maven {
                name = "folder"
                url = uri(rootDir.resolve("../../target/maven"))
            }
        }
        publications.create<MavenPublication>("maven") {
            pom {
                name = project.name
                description = project.provider { project.description }
                url = "https://github.com/GNP50/spanscope"
                licenses {
                    license {
                        name = "MIT"
                        url = "https://opensource.org/license/mit"
                    }
                    license {
                        name = "Apache-2.0"
                        url = "https://www.apache.org/licenses/LICENSE-2.0"
                    }
                }
                developers {
                    developer {
                        id = "GNP50"
                        name = "GNP50"
                        url = "https://github.com/GNP50"
                    }
                }
                scm {
                    url = "https://github.com/GNP50/spanscope"
                    connection = "scm:git:https://github.com/GNP50/spanscope.git"
                    developerConnection = "scm:git:ssh://git@github.com/GNP50/spanscope.git"
                }
            }
        }
    }
}
