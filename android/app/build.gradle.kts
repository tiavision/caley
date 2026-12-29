import java.util.Properties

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
