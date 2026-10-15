import org.gradle.internal.os.OperatingSystem
import java.util.Properties

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.android)
    alias(libs.plugins.kotlin.compose)
}

// Repo root, four levels up from apps/android/app.
val repoRoot: File = rootProject.projectDir.parentFile.parentFile
val ffiCrateDir = File(repoRoot, "crates/ffi")
val generatedBindings = layout.buildDirectory.dir("generated/uniffi")
val jniLibsDir = layout.projectDirectory.dir("src/main/jniLibs")

/**
 * ABIs built for a release. Debug builds do one, because compiling the
 * shared core four times turns a one-minute edit into a five-minute one.
 */
val releaseAbis = listOf("arm64-v8a", "armeabi-v7a", "x86_64")
val debugAbis = listOf("arm64-v8a")

fun cargo(vararg args: String): List<String> =
    if (OperatingSystem.current().isWindows) {
        listOf("cmd", "/c", "cargo") + args
    } else {
        listOf("cargo") + args
    }

/**
 * Build the Rust cdylib for each ABI and drop the .so files where the
 * packager expects them.
 *
 * Requires `cargo-ndk` (`cargo install cargo-ndk`) and an NDK on
 * ANDROID_NDK_HOME. cargo-ndk is what supplies the right linker and API
 * level per ABI; a bare `cargo build --target aarch64-linux-android` needs
 * that configured by hand.
 */
val buildRustLibrary by tasks.registering(Exec::class) {
    group = "rust"
    description = "Compile crates/ffi for the Android ABIs."

    val abis = if (project.gradle.startParameter.taskNames.any { it.contains("Release") }) {
        releaseAbis
    } else {
        debugAbis
    }

    val profile = if (abis === releaseAbis) "release" else "debug"

    workingDir = repoRoot
    commandLine(
        cargo(
            "ndk",
            *abis.flatMap { listOf("-t", it) }.toTypedArray(),
            "-o", jniLibsDir.asFile.absolutePath,
            "build",
            "-p", "pm-ffi",
            *(if (profile == "release") arrayOf("--release") else emptyArray()),
        )
    )

    inputs.dir(File(ffiCrateDir, "src"))
    inputs.dir(File(repoRoot, "crates/core/src"))
    inputs.file(File(repoRoot, "Cargo.lock"))
    outputs.dir(jniLibsDir)
}

/**
 * Generate the Kotlin bindings from the compiled library.
 *
 * UniFFI reads the exported surface out of the .so, so this has to run
 * after [buildRustLibrary], not before.
 */
val generateUniffiBindings by tasks.registering(Exec::class) {
    group = "rust"
    description = "Generate Kotlin bindings from the compiled pm-ffi library."
    dependsOn(buildRustLibrary)

    val library = jniLibsDir.file("arm64-v8a/libpm_ffi.so").asFile

    workingDir = repoRoot
    commandLine(
        cargo(
            "run",
            "-p", "pm-ffi",
            "--features", "cli",
            "--bin", "uniffi-bindgen",
            "--",
            "generate",
            "--library", library.absolutePath,
            "--language", "kotlin",
            "--out-dir", generatedBindings.get().asFile.absolutePath,
        )
    )

    inputs.file(library)
    outputs.dir(generatedBindings)
}

/**
 * Settings baked into the app, read from `apps/android/local.properties`
 * (gitignored) or `-P` on the command line:
 *
 *   pm.serverUrl=https://puntos.example.org
 *   pm.chipKey=<64 hex characters, the same as CHIP_KEY on the server>
 *   pm.chipKeyVersion=1
 */
val localProps = Properties().apply {
    val f = rootProject.file("local.properties")
    if (f.exists()) f.inputStream().use { load(it) }
}
fun setting(name: String, default: String): String =
    (project.findProperty(name) as String?) ?: localProps.getProperty(name, default)

android {
    namespace = "com.pointmanagement"
    compileSdk = 36

    defaultConfig {
        applicationId = "com.pointmanagement"
        minSdk = 24
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.0"

        // 10.0.2.2 is the host machine as seen from the Android emulator.
        buildConfigField("String", "SERVER_URL", "\"${setting("pm.serverUrl", "http://10.0.2.2:8080")}\"")
        buildConfigField("String", "CHIP_KEY", "\"${setting("pm.chipKey", "")}\"")
        buildConfigField("int", "CHIP_KEY_VERSION", setting("pm.chipKeyVersion", "1"))
    }

    buildTypes {
        debug {
            isMinifyEnabled = false
            // Plain HTTP only in debug builds, for a server on the local network.
            manifestPlaceholders["cleartext"] = "true"
        }
        release {
            isMinifyEnabled = true
            manifestPlaceholders["cleartext"] = "false"
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlin {
        compilerOptions {
            jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
        }
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    sourceSets {
        getByName("main") {
            // Generated bindings are compiled, never committed.
            java.srcDir(generatedBindings)
            jniLibs.srcDir(jniLibsDir)
        }
    }

    packaging {
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
    }
}

// Kotlin cannot compile until the bindings exist.
tasks.withType<org.jetbrains.kotlin.gradle.tasks.KotlinCompile>().configureEach {
    dependsOn(generateUniffiBindings)
}

// The packager reads jniLibs, which the Rust build writes. Gradle refuses to
// guess that order, so it is declared for every variant's merge task.
tasks.matching { it.name.startsWith("merge") && it.name.endsWith("JniLibFolders") }
    .configureEach { dependsOn(buildRustLibrary) }

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.lifecycle.runtime.ktx)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.process)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.biometric)

    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.graphics)
    implementation(libs.androidx.compose.ui.tooling.preview)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.compose.material.icons.core)
    debugImplementation(libs.androidx.compose.ui.tooling)

    implementation(libs.okhttp)

    implementation(libs.camerax.core)
    implementation(libs.camerax.camera2)
    implementation(libs.camerax.lifecycle)
    implementation(libs.camerax.view)
    implementation(libs.mlkit.barcode)

    // UniFFI-generated Kotlin calls into the .so through JNA.
    implementation(variantOf(libs.jna) { artifactType("aar") })

    testImplementation(libs.junit)
}
