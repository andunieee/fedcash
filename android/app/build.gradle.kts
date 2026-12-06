import java.io.File
import java.util.Properties
import javax.inject.Inject
import org.gradle.api.DefaultTask
import org.gradle.api.file.DirectoryProperty
import org.gradle.api.provider.ListProperty
import org.gradle.api.provider.Property
import org.gradle.api.tasks.Input
import org.gradle.api.tasks.Internal
import org.gradle.api.tasks.OutputDirectory
import org.gradle.api.tasks.TaskAction
import org.gradle.process.ExecOperations

plugins {
    alias(libs.plugins.android.application)
}

/** The ABIs to build the Rust library for: `-PrustAbis=arm64-v8a` keeps the release APK to phones. */
val rustAbis = (findProperty("rustAbis") as String? ?: "arm64-v8a,x86_64").split(',').map { it.trim() }

/** The Android SDK and NDK the Rust library is built with. */
val sdkHome = System.getenv("ANDROID_HOME") ?: System.getenv("ANDROID_SDK_ROOT") ?: ""
/** The newest platform installed: a build script of a dependency reads its android.jar. */
val sdkJar = File(sdkHome, "platforms").listFiles()
    ?.filter { File(it, "android.jar").isFile }
    ?.maxByOrNull { it.name.substringAfter("android-").substringBefore('.').toIntOrNull() ?: 0 }
    ?.let { "${it.path}/android.jar" } ?: ""
val sdkNdk = System.getenv("ANDROID_NDK_HOME") ?: ""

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

    // The wallet for real bitcoin, and the test wallet for Mutinynet (signet). They are separate apps so both can be
    // installed side by side, and so an update of one can never replace the other.
    flavorDimensions += "network"
    productFlavors {
        create("mainnet") {
            dimension = "network"
        }
        create("mutinynet") {
            dimension = "network"
            applicationIdSuffix = ".mutinynet"
        }
    }

    // The Rust library is generated per variant (the flavors differ by Cargo features), not read from here.
    sourceSets.getByName("main") {
        jniLibs.directories.clear()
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

/**
 * Runs cargo-ndk for one variant into a directory of its own: the mainnet and Mutinynet libraries differ by Cargo
 * features, so they cannot share an output (or be built in one Gradle run otherwise).
 *
 * RocksDB (the fedimint client's database) is C++ linked against libc++_shared, which cargo-ndk copies next to the
 * library.
 */
abstract class BuildRustLibrary : DefaultTask() {
    @get:Input abstract val features: ListProperty<String>
    @get:Input abstract val abis: ListProperty<String>
    @get:Input abstract val androidHome: Property<String>
    @get:Input abstract val androidJar: Property<String>
    @get:Input abstract val ndkHome: Property<String>
    @get:Internal abstract val projectDir: DirectoryProperty
    @get:OutputDirectory abstract val outputDir: DirectoryProperty

    @get:Inject abstract val execOperations: ExecOperations

    @TaskAction
    fun build() {
        val libraryDir = outputDir.get().asFile
        libraryDir.mkdirs()
        execOperations.exec {
            workingDir(projectDir.get().asFile)
            environment("ANDROID_HOME", androidHome.get())
            // The newest platform installed: a build script of a dependency reads its android.jar.
            environment("ANDROID_JAR", androidJar.get())
            // aws-lc-sys (through iroh's TLS) looks for the NDK under these names.
            environment("ANDROID_NDK_ROOT", ndkHome.get())
            environment("ANDROID_NDK", ndkHome.get())
            commandLine(listOf("cargo", "ndk",
                "-o", libraryDir.absolutePath,
                "--platform", "26",
                "--link-libcxx-shared") +
                abis.get().flatMap { listOf("-t", it) } +
                listOf("build", "--lib", "--release") +
                features.get().flatMap { listOf("--features", it) })
        }
    }
}

// Each variant gets its own Cargo build: the Mutinynet flavor turns on the `mutinynet` feature.
androidComponents {
    onVariants { variant ->
        val flavor = variant.productFlavors.single { it.first == "network" }.second
        val task = tasks.register<BuildRustLibrary>(
            "buildRustLibrary${variant.name.replaceFirstChar { it.uppercaseChar() }}"
        ) {
            features.set(if (flavor == "mutinynet") listOf("mutinynet") else emptyList())
            abis.set(rustAbis)
            androidHome.set(sdkHome)
            androidJar.set(sdkJar)
            ndkHome.set(sdkNdk)
            projectDir.set(rootProject.projectDir.parentFile)
            outputDir.set(layout.buildDirectory.dir("rustJniLibs/${variant.name}"))
        }
        variant.sources.jniLibs?.addGeneratedSourceDirectory(task, BuildRustLibrary::outputDir)
    }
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
