import org.jetbrains.kotlin.gradle.dsl.JvmTarget

// What needs no Android: the server's API, the sign-in, the offline copy, reading and writing mail, the wiki's
// tree and dates. Its tests run on any JVM (`./gradlew :core:test`).
plugins {
    alias(libs.plugins.kotlin.jvm)
    alias(libs.plugins.kotlin.serialization)
}

java {
    sourceCompatibility = JavaVersion.VERSION_17
    targetCompatibility = JavaVersion.VERSION_17
}

kotlin {
    compilerOptions { jvmTarget = JvmTarget.JVM_17 }
}

dependencies {
    api(libs.okhttp)
    api(libs.serialization.json)
    api(libs.coroutines.core)
    api(libs.commonmark)
    api(libs.commonmark.tables)
    api(libs.commonmark.strikethrough)
    api(libs.commonmark.tasks)
    implementation(libs.commonmark.autolink)
    implementation(libs.mime4j)
    implementation(libs.jsoup)
    testImplementation(kotlin("test-junit5"))
    testImplementation(libs.coroutines.test)
    testImplementation(libs.okhttp.mockwebserver)
}

tasks.test { useJUnitPlatform() }
