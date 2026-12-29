import java.util.Properties
import java.util.zip.ZipFile
import javax.xml.parsers.DocumentBuilderFactory

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
}

// The release signing key: keystore.properties beside settings.gradle.kts (storeFile, password, keyAlias; never in git).
// Without it a release build is unsigned.
val keystore = Properties().apply { rootProject.file("keystore.properties").takeIf { it.exists() }?.inputStream()?.use { load(it) } }

android {
    namespace = "app.caley"
    compileSdk { version = release(37) { minorApiLevel = 2 } }

    defaultConfig {
        // The app's name for good: Android and Google's registration know it by this, and another one is another app.
        // (The code's package and the sign-in's address, app.caley://signed-in, are apart from it.)
        applicationId = "dev.tiaforge.caley"
        minSdk = 26
        targetSdk = 37
        versionCode = providers.gradleProperty("caley.versionCode").getOrElse("1").toInt()
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        versionName = providers.gradleProperty("caley.version").getOrElse("dev")
    }
    signingConfigs {
        if (keystore.containsKey("storeFile")) create("release") {
            storeFile = file(keystore.getProperty("storeFile"))
            storePassword = keystore.getProperty("password")
            keyAlias = keystore.getProperty("keyAlias")
            keyPassword = keystore.getProperty("password")
        }
    }
    buildTypes {
        release {
            signingConfig = signingConfigs.findByName("release")
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildFeatures {
        compose = true
        buildConfig = true
    }
    // (Google Play gives each phone its part of a bundle; both languages stay in it, so that either can be chosen offline)
    bundle { language { enableSplit = false } }
    androidResources { generateLocaleConfig = true }
    packaging { resources.excludes += setOf("META-INF/{AL2.0,LGPL2.1,DEPENDENCIES,LICENSE*,NOTICE*}") }
    // (what both the tests on the JVM and those on a phone put on the demo server)
    for (tests in listOf("test", "androidTest")) sourceSets.getByName(tests).kotlin.directories += "src/sharedTest/kotlin"
    testOptions { unitTests.isIncludeAndroidResources = true }
}

dependencies {
    implementation(project(":core"))
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.material3)
    implementation(libs.compose.foundation)
    implementation(libs.activity.compose)
    implementation(libs.core.ktx)
    implementation(libs.browser)
    implementation(libs.navigation.compose)
    implementation(libs.lifecycle.process)
    implementation(libs.work)
    implementation(libs.coil.compose)
    implementation(libs.coil.okhttp)
    implementation(libs.unifiedpush)
    testImplementation(platform(libs.compose.bom))
    testImplementation(kotlin("test-junit"))
    testImplementation(libs.robolectric)
    testImplementation(libs.compose.ui.test)
    androidTestImplementation(platform(libs.compose.bom))
    androidTestImplementation(libs.compose.ui.test)
    debugImplementation(platform(libs.compose.bom))
    debugImplementation(libs.compose.ui.test.manifest)
}

// The libraries in the app with their licences, for its settings (Licences.kt): `./gradlew :app:licences` writes the
// list, committed; the App workflow finds it stale. Those of the built web pages come with each page (frontend/scripts/licences.ts).
abstract class WriteLicences : DefaultTask() {
    @get:Input abstract val list: ListProperty<String>
    @get:OutputFile abstract val into: RegularFileProperty

    @TaskAction fun write() = into.get().asFile.writeText(list.get().joinToString(",\n", "[\n", "\n]\n"))
}

tasks.register<WriteLicences>("licences") {
    into = layout.projectDirectory.file("src/main/assets/licences/libraries.json")
    list = provider {
        val runtime = configurations.getByName("releaseRuntimeClasspath")
        val jars = runtime.incoming.artifactView { lenient(true) }.artifacts.associate { it.id.componentIdentifier to it.file }
        fun pom(group: String, name: String, version: String): org.w3c.dom.Element {
            val file = configurations.detachedConfiguration(dependencies.create("$group:$name:$version@pom")).apply { isTransitive = false }.singleFile
            return DocumentBuilderFactory.newInstance().newDocumentBuilder().parse(file).documentElement
        }
        fun org.w3c.dom.Element.child(name: String) = (0 until childNodes.length).map { childNodes.item(it) }.filterIsInstance<org.w3c.dom.Element>().firstOrNull { it.tagName == name }
        // (a library whose own description names no licence has its parent's)
        fun licence(group: String, name: String, version: String): String {
            val about = pom(group, name, version)
            about.child("licenses")?.child("license")?.child("name")?.textContent?.trim()?.let { return it }
            val parent = about.child("parent") ?: return ""
            fun of(what: String) = parent.child(what)!!.textContent.trim()
            return licence(of("groupId"), of("artifactId"), of("version"))
        }
        // the library's own licence and notice, where it brings them
        fun text(file: File?): String = if (file == null || file.extension !in setOf("jar", "aar")) "" else ZipFile(file).use { zip ->
            zip.entries().toList().filter { Regex("(META-INF/)?([^/]+/)?(LICENSE|NOTICE)(\\.(txt|md))?").matches(it.name) }.sortedBy { it.name }.joinToString("\n\n") { zip.getInputStream(it).reader().readText().trim() }
        }
        runtime.incoming.resolutionResult.allComponents.mapNotNull { it.id as? ModuleComponentIdentifier }.distinct().sortedBy { "${it.group}:${it.module}" }
            // (the libraries of one maker that say the same are one entry)
            .groupBy { Triple(it.group, licence(it.group, it.module, it.version), text(jars[it])) }.keys
            .map { (group, licence, text) -> groovy.json.JsonOutput.toJson(linkedMapOf("name" to group, "licence" to licence, "text" to text)) }
    }
}
