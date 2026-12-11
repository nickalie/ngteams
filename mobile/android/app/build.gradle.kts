// The ngteams Android app: Compose over the binding of the Rust facade (:core), in two distributions. `github` is
// the APK on the GitHub release. `play` is the bundle of Google Play, which must hold no self-update (a Play rule).
import com.android.build.api.artifact.SingleArtifact
import com.android.build.api.variant.HostTestBuilder

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.roborazzi)
}

// The SHA-256 of the APK key certificate (packaging/android/apk-certificate.sha256, as scripts/sign-android.sh reads it):
// one line of 64 lowercase hex digits, or the placeholder "no-key-yet", which gives an empty value.
val apkCertificate =
    providers
        .fileContents(rootProject.layout.projectDirectory.file("../../packaging/android/apk-certificate.sha256"))
        .asText
        .map { text ->
            val value =
                text
                    .lines()
                    .map(String::trim)
                    .filter { it.isNotEmpty() && !it.startsWith("#") }
                    .joinToString("")
            when {
                value == "no-key-yet" -> ""
                Regex("[0-9a-f]{64}").matches(value) -> value
                else -> error("packaging/android/apk-certificate.sha256 must hold one SHA-256 or no-key-yet")
            }
        }

android {
    namespace = "com.nickalie.ngteams"
    compileSdk =
        libs.versions.compileSdk
            .get()
            .toInt()

    defaultConfig {
        applicationId = "com.nickalie.ngteams"
        minSdk =
            libs.versions.minSdk
                .get()
                .toInt()
        targetSdk =
            libs.versions.targetSdk
                .get()
                .toInt()
        // a release build sets both from the release run; local builds keep these
        versionCode = providers.gradleProperty("ngteams.versionCode").orNull?.toInt() ?: 1
        versionName = providers.gradleProperty("ngteams.versionName").orNull ?: "0.1.0"
        // the instrumented tests of scripts/android-e2e.sh (src/androidTest), which run on the qa build
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        ndk {
            // a literal, because lint reads it (ChromeOsAbiSupport)
            abiFilters += setOf("arm64-v8a", "x86_64")
            val abis =
                providers
                    .gradleProperty("ngteams.abis")
                    .get()
                    .split(",")
                    .toSet()
            check(abiFilters == abis) { "abiFilters $abiFilters must be ngteams.abis $abis (gradle.properties)" }
        }
    }

    buildTypes {
        release {
            // the size budget of the APK (scripts/check-android-apk.sh) holds for the shrunk release build
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"))
        }
        // The build of the emulator e2e tests (scripts/android-e2e.sh): debuggable, with its own application id, so
        // it never replaces an installed github build. It is never released: no release workflow builds it, and a
        // release must name the github or play release tasks, never `assemble`.
        create("qa") {
            initWith(getByName("debug"))
            applicationIdSuffix = ".qa"
            versionNameSuffix = "-qa"
            matchingFallbacks += "debug"
        }
    }

    testBuildType = "qa"

    buildFeatures {
        compose = true
        buildConfig = true
    }

    flavorDimensions += "distribution"
    productFlavors {
        create("github") {
            dimension = "distribution"
            isDefault = true
            // the self-update installs only an APK with this certificate; empty (self-update off) while no key exists
            buildConfigField("String", "APK_CERTIFICATE_SHA256", "\"${apkCertificate.get()}\"")
        }
        create("play") {
            dimension = "distribution"
        }
    }

    testOptions {
        unitTests {
            // Robolectric (the Roborazzi shots) draws with the resources of the app
            isIncludeAndroidResources = true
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
    // the Play build is only for release: a debug build of it doubles each test run
    beforeVariants(selector().withFlavor("distribution" to "play").withBuildType("debug")) { it.enable = false }
    beforeVariants(selector().withFlavor("distribution" to "play").withBuildType("qa")) { it.enable = false }
    // AGP makes a Compose Preview task for each variant, and that task needs the unit test component of the variant.
    // The release and qa unit tests exist only for it: `test` (and thus `check`) runs the debug unit tests only.
    // AGP makes unit tests for the testBuildType (qa) only, so the debug ones are enabled here too.
    beforeVariants(selector().withBuildType("release")) {
        it.hostTests[HostTestBuilder.UNIT_TEST_TYPE]?.enable = true
    }
    beforeVariants(selector().withBuildType("debug")) {
        it.hostTests[HostTestBuilder.UNIT_TEST_TYPE]?.enable = true
    }
    onVariants(selector().withFlavor("distribution" to "play")) { variant ->
        val name = variant.name.replaceFirstChar(Char::uppercase)
        val check =
            tasks.register<NoSelfUpdate>("check${name}NoSelfUpdate") {
                manifest.set(variant.artifacts.get(SingleArtifact.MERGED_MANIFEST))
            }
        tasks.named("check") { dependsOn(check) }
    }
}

// AGP adds the test tasks of the variants to `test` when it evaluates the project
afterEvaluate {
    tasks.named("test") {
        setDependsOn(
            dependsOn.filterNot {
                val name = (it as? TaskProvider<*>)?.name.orEmpty()
                name.endsWith("ReleaseUnitTest") || name.endsWith("QaUnitTest")
            },
        )
    }
}

/** Fails when the merged manifest of a Play build can install packages: Play forbids an app that updates itself. */
abstract class NoSelfUpdate : DefaultTask() {
    @get:InputFile
    @get:PathSensitive(PathSensitivity.NONE)
    abstract val manifest: RegularFileProperty

    @TaskAction
    fun verify() {
        val permission = "REQUEST_INSTALL_PACKAGES"
        check(permission !in manifest.get().asFile.readText()) { "the manifest of the Play build asks for $permission" }
    }
}

kotlin {
    compilerOptions {
        allWarningsAsErrors.set(true)
        progressiveMode.set(true)
    }
}

// The host build of libteams_mobile.so that scripts/build-android.sh makes with the bindings. The JVM tests load it
// through JNA, so the shots use the theme catalog of the desktop.
val hostLibDir =
    providers
        .gradleProperty("ngteams.hostLibDir")
        .orElse(
            rootProject.layout.projectDirectory
                .dir("../../target/debug")
                .asFile.absolutePath,
        )

tasks.withType<Test>().configureEach {
    // The SDK 36 sandbox of Robolectric reaches into java.base: the FileDescriptor internals, and the cleaner that
    // its SystemCleaner gives to the UniFFI bindings.
    jvmArgs(
        "--add-opens=java.base/jdk.internal.access=ALL-UNNAMED",
        "--add-exports=java.base/jdk.internal.ref=ALL-UNNAMED",
    )
    // Mobile.start gives one facade to the whole JVM: a JVM for each test class keeps the facade data of one class
    // (AppTest writes to it) away from the others
    forkEvery = 1
    val dir = hostLibDir.get()
    inputs.file("$dir/libteams_mobile.so").withPropertyName("hostLib").withPathSensitivity(PathSensitivity.NONE)
    systemProperty("jna.library.path", dir)
    // NgTeamsApplication loads the library with System.loadLibrary, as on the device
    systemProperty("java.library.path", dir)
}

roborazzi {
    // the goldens are committed next to the tests that write them
    outputDir.set(file("src/test/screenshots"))
}

dependencies {
    implementation(project(":core"))

    implementation(libs.androidx.core.ktx)
    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.webkit)
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.ui)
    implementation(libs.compose.ui.tooling.preview)
    implementation(libs.compose.material3)
    debugImplementation(libs.compose.ui.tooling)
    debugImplementation(libs.compose.ui.test.manifest)

    // JNA's jar holds the host dispatch library that the JVM tests need (the aar holds only the Android ones)
    testImplementation(libs.jna)
    testImplementation(libs.junit)
    testImplementation(libs.kotlinx.coroutines.test)
    testImplementation(libs.androidx.test.ext.junit)
    testImplementation(libs.robolectric)
    testImplementation(libs.roborazzi)
    testImplementation(libs.roborazzi.compose)
    testImplementation(libs.roborazzi.junit.rule)
    testImplementation(platform(libs.compose.bom))
    testImplementation(libs.compose.ui.test.junit4)

    androidTestImplementation(libs.androidx.test.runner)
    // the e2e tests answer the file picker of the system with the certificate authority of the harness
    androidTestImplementation(libs.androidx.test.espresso.intents)
    androidTestImplementation(libs.androidx.test.ext.junit)
    androidTestImplementation(platform(libs.compose.bom))
    androidTestImplementation(libs.compose.ui.test.junit4)
}
