// The binding of the Rust facade: the Kotlin that UniFFI generates for crates/teams-mobile and its
// libteams_mobile.so for each ABI. scripts/build-android.sh writes both under generated/ (never committed),
// outside build/ so that a Gradle clean keeps them.
// The bindings load the library through JNA.
plugins {
    alias(libs.plugins.android.library)
}

// relative to the module, as the variant API takes them
val uniffiBindings = "generated/uniffi/kotlin"
val nativeLibs = "generated/jniLibs"

// The qa build of the e2e tests takes the test-support library (x86_64 only), which can sign in at the harness's
// made-up Entra. No other build takes it, and the app refuses to run on it outside qa.
val nativeLibsQa = "generated/jniLibs-qa"

android {
    namespace = "com.nickalie.ngteams.core"
    compileSdk =
        libs.versions.compileSdk
            .get()
            .toInt()

    defaultConfig {
        minSdk =
            libs.versions.minSdk
                .get()
                .toInt()
        consumerProguardFiles("consumer-rules.pro")
    }

    buildTypes {
        create("qa") {
            initWith(getByName("debug"))
        }
    }

    lint {
        warningsAsErrors = true
        abortOnError = true
        checkDependencies = true
        // These checks change with the calendar, not with the code. An upgrade is an edit of libs.versions.toml.
        disable += setOf("OldTargetApi", "NewerVersionAvailable", "GradleDependency", "AndroidGradlePluginVersion")
    }
}

androidComponents {
    onVariants { variant ->
        variant.sources.kotlin?.addStaticSourceDirectory(uniffiBindings)
        variant.sources.jniLibs?.addStaticSourceDirectory(if (variant.buildType == "qa") nativeLibsQa else nativeLibs)
    }
}

kotlin {
    compilerOptions {
        allWarningsAsErrors.set(true)
        progressiveMode.set(true)
    }
}

dependencies {
    // the Java side of the TLS verifier of the Rust library (JNI_OnLoad gives it the context of the app)
    implementation(libs.rustls.platform.verifier)
    // the public types of the generated bindings are JNA's (Pointer, Structure)
    api(libs.jna) {
        artifact {
            type = "aar"
        }
    }
    // the @RequiresApi of the generated cleaner (uniffi.toml: `android = true`)
    implementation(libs.androidx.annotation)
    // the generated async calls are suspend functions
    api(libs.kotlinx.coroutines.core)
    implementation(libs.kotlinx.coroutines.android)
}

// The generated sources come from scripts/build-android.sh, not from Gradle. Say so, instead of a failure on symbols
// or an APK without the library of an ABI.
val checkGeneratedCore =
    tasks.register("checkGeneratedCore") {
        val abis =
            providers
                .gradleProperty("ngteams.abis")
                .get()
                .split(",")
        val required =
            listOf("$uniffiBindings/com/nickalie/ngteams/core/ffi/teams_mobile.kt") +
                abis.map { "$nativeLibs/$it/libteams_mobile.so" }
        val files = required.map { layout.projectDirectory.file(it).asFile }
        doLast {
            val missing = files.filterNot { it.isFile }
            check(missing.isEmpty()) {
                "missing:\n" + missing.joinToString("\n") { "  $it" } +
                    "\nrun scripts/build-android.sh (it builds the Rust facade for each ABI and writes its " +
                    "Kotlin bindings)"
            }
        }
    }

tasks.named("preBuild") {
    dependsOn(checkGeneratedCore)
}

// the library of the qa build: only the APK of the e2e tests needs it, so only its packaging asks for it
val checkGeneratedQa =
    tasks.register("checkGeneratedQa") {
        val library = layout.projectDirectory.file("$nativeLibsQa/x86_64/libteams_mobile.so").asFile
        doLast {
            check(library.isFile) {
                "missing:\n  $library\nrun scripts/build-android.sh with a qa task (it builds the test-support library)"
            }
        }
    }

tasks.matching { it.name == "mergeQaJniLibFolders" }.configureEach {
    dependsOn(checkGeneratedQa)
}
