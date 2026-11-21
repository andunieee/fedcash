import java.util.Properties

plugins {
    alias(libs.plugins.android.application)
}

// Shared signing material lives outside the repository. Without it the debug build is signed
// with the debug key.
val signingFile = file(System.getenv("FEDCASH_SIGNING") ?: "/home/andunie/android-release/signing.properties")
val signingProperties = Properties().apply {
    if (signingFile.exists()) {
        signingFile.inputStream().use { load(it) }
    }
}

android {
    namespace = "dev.fedcash.wallet"
    compileSdk {
        version = release(36) {
            minorApiLevel = 1
        }
    }

    defaultConfig {
        applicationId = "dev.fedcash.wallet"
        minSdk = 26
        targetSdk = 36
        versionCode = 1
        versionName = "0.1"

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    signingConfigs {
        if (signingFile.exists()) {
            create("release") {
                storeFile = file(signingProperties.getProperty("storeFile"))
                storePassword = signingProperties.getProperty("storePassword")
                keyAlias = signingProperties.getProperty("keyAlias")
                keyPassword = signingProperties.getProperty("keyPassword")
            }
        }
    }

    buildTypes {
        debug {
            signingConfigs.findByName("release")?.let { signingConfig = it }
        }
        release {
            isMinifyEnabled = false
            signingConfigs.findByName("release")?.let { signingConfig = it }
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildFeatures {
        viewBinding = true
    }
}

// RocksDB (the fedimint client's database) is C++ linked against libc++_shared, which is
// copied next to the library.
tasks.register<Exec>("buildRustLibrary") {
    workingDir("../..")
    val androidHome = System.getenv("ANDROID_HOME") ?: System.getenv("ANDROID_SDK_ROOT") ?: ""
    environment("ANDROID_HOME", androidHome)
    environment("ANDROID_JAR", "$androidHome/platforms/android-36/android.jar")
    // aws-lc-sys (through iroh's TLS) looks for the NDK under these names.
    val ndk = System.getenv("ANDROID_NDK_HOME") ?: ""
    environment("ANDROID_NDK_ROOT", ndk)
    environment("ANDROID_NDK", ndk)
    commandLine("cargo", "ndk",
        "-o", "android/app/src/main/jniLibs/",
        "-t", "arm64-v8a",
        "-t", "x86_64",
        "--platform", "26",
        "--link-libcxx-shared",
        "build", "--lib", "--release")
}

tasks.named("preBuild") {
    dependsOn("buildRustLibrary")
}

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.appcompat)
    implementation(libs.material)
    implementation(libs.androidx.constraintlayout)
    testImplementation(libs.junit)
    androidTestImplementation(libs.androidx.junit)
    androidTestImplementation(libs.androidx.espresso.core)
    implementation(libs.androidx.startup.runtime)
    implementation(libs.androidx.camera.camera2)
    implementation(libs.androidx.camera.lifecycle)
}
