import java.util.Properties

plugins {
    alias(libs.plugins.android.application)
}

/** The ABIs to build the Rust library for: `-PrustAbis=arm64-v8a` keeps the release APK to phones. */
val rustAbis = (findProperty("rustAbis") as String? ?: "arm64-v8a,x86_64").split(',').map { it.trim() }
/** Cargo features of the Rust library: `-PrustFeatures=mutinynet` builds the Mutinynet wallet. */
val rustFeatures = findProperty("rustFeatures") as String? ?: ""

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
        // The version is the git tag (Cargo.toml has no version field). -Pversion or VERSION overrides the
        // lookup: the release workflow passes the tag it was started from.
        val appVersion = (providers.gradleProperty("version").orNull ?: System.getenv("VERSION"))
            ?.takeIf { it.isNotBlank() }
            ?: runCatching {
                providers.exec {
                    workingDir = rootProject.projectDir.parentFile
                    commandLine("git", "describe", "--tags", "--abbrev=0", "--match", "v*")
                    isIgnoreExitValue = true
                }.standardOutput.asText.get().trim()
            }.getOrDefault("").takeIf { it.isNotBlank() }
            ?: "0.0.0"
        versionName = appVersion.removePrefix("v")
        // 0.1.0 -> 1000, 1.4.7 -> 1004007
        versionCode = maxOf(1, appVersion.removePrefix("v").split(".").map { it.toIntOrNull() ?: 0 }
            .let { (it.getOrElse(0) { 0 } * 1_000_000) + (it.getOrElse(1) { 0 } * 1_000) + it.getOrElse(2) { 0 } })

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        ndk {
            abiFilters += rustAbis
        }
    }

    packaging {
        // Compressed in the APK and extracted on install: the library is most of the download.
        jniLibs.useLegacyPackaging = true
    }

    // Signing, in order of precedence:
    //   1. ANDROID_KEYSTORE (path), ANDROID_KEYSTORE_PASSWORD, ANDROID_KEY_ALIAS and ANDROID_KEY_PASSWORD, as
    //      environment variables or gradle properties. CI sets these from the ANDROID_KEYSTORE_* secrets (release.yml).
    //   2. The signing properties file (storeFile, storePassword, keyAlias, keyPassword): the file named by
    //      ANDROID_SIGNING_PROPERTIES or FEDCASH_SIGNING, else android/keystore.properties, else the shared
    //      ~/android-release/signing.properties. This is what makes local builds use the stable key without
    //      exporting anything.
    // Both the debug and the release build use it when configured, so a debug APK can update a release one (and the
    // other way around) instead of carrying the machine-local debug certificate.
    // Without any of them both are signed with the debug key, so they install but cannot be updated from a build
    // signed by someone else. CI exports unset secrets as empty strings, so treat blank as missing.
    fun secret(name: String) =
        (System.getenv(name) ?: findProperty(name) as String?)?.takeIf { it.isNotBlank() }
    val signingProperties = (secret("ANDROID_SIGNING_PROPERTIES") ?: System.getenv("FEDCASH_SIGNING"))
        ?.let { file(it) }
        ?: listOf(
            rootProject.file("keystore.properties"),
            file(System.getProperty("user.home")).resolve("android-release/signing.properties"),
        ).firstOrNull { it.isFile }
    val shared = signingProperties?.takeIf { it.isFile }?.let { propertiesFile ->
        Properties().apply { propertiesFile.inputStream().use { load(it) } }
    }
    val releaseKeystore = secret("ANDROID_KEYSTORE") ?: shared?.getProperty("storeFile")
    if (releaseKeystore != null) {
        val storePassword = secret("ANDROID_KEYSTORE_PASSWORD")
            ?: shared?.getProperty("storePassword")
            ?: error("$releaseKeystore is set but neither ANDROID_KEYSTORE_PASSWORD nor the signing properties file has the password")
        signingConfigs.create("release") {
            storeFile = file(releaseKeystore)
            this.storePassword = storePassword
            keyAlias = secret("ANDROID_KEY_ALIAS") ?: shared?.getProperty("keyAlias") ?: "hyperb"
            // PKCS12 keystores use one password for the store and the key; JKS may have a separate one.
            keyPassword = secret("ANDROID_KEY_PASSWORD") ?: shared?.getProperty("keyPassword") ?: storePassword
        }
    }

    val appSigningConfig = signingConfigs.getByName(if (releaseKeystore != null) "release" else "debug")
    buildTypes {
        debug {
            signingConfig = appSigningConfig
        }
        release {
            isMinifyEnabled = false
            signingConfig = appSigningConfig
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
    // The newest platform installed: a build script of a dependency reads its android.jar.
    val jar = File("$androidHome/platforms").listFiles()?.filter { File(it, "android.jar").isFile }
        ?.maxByOrNull { it.name.substringAfter("android-").substringBefore('.').toIntOrNull() ?: 0 }
    environment("ANDROID_JAR", "${jar}/android.jar")
    // aws-lc-sys (through iroh's TLS) looks for the NDK under these names.
    val ndk = System.getenv("ANDROID_NDK_HOME") ?: ""
    environment("ANDROID_NDK_ROOT", ndk)
    environment("ANDROID_NDK", ndk)
    commandLine(listOf("cargo", "ndk",
        "-o", "android/app/src/main/jniLibs/",
        "--platform", "26",
        "--link-libcxx-shared") +
        rustAbis.flatMap { listOf("-t", it) } +
        listOf("build", "--lib", "--release") +
        (if (rustFeatures.isEmpty()) listOf() else listOf("--features", rustFeatures)))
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
