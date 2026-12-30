description = "Measures each request of a servlet container, such as that of Spring Boot, with spanscope"

dependencies {
    api(project(":spanscope-java"))
    compileOnly("jakarta.servlet:jakarta.servlet-api:6.0.0")
    testImplementation("org.eclipse.jetty.ee10:jetty-ee10-servlet:12.0.16")
}

publishing.publications.named<MavenPublication>("maven") { from(components["java"]) }
