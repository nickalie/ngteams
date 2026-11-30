import com.diffplug.gradle.spotless.SpotlessExtension
import io.gitlab.arturbosch.detekt.extensions.DetektExtension
import org.gradle.api.tasks.testing.logging.TestExceptionFormat
import org.gradle.api.tasks.testing.logging.TestLogEvent
import java.time.Duration

plugins {
    // the root's own `check`, for the Spotless check of the root build scripts
    base
    alias(libs.plugins.android.application) apply false
    alias(libs.plugins.android.library) apply false
    alias(libs.plugins.kotlin.android) apply false
    alias(libs.plugins.kotlin.compose) apply false
    alias(libs.plugins.roborazzi) apply false
    alias(libs.plugins.spotless)
    alias(libs.plugins.detekt) apply false
}

// The lint gate of each module: ktlint through Spotless for the format, detekt with the Compose rules for static
// analysis. Both are part of `check`. Each module sets Android Lint and the Kotlin compiler.
val ktlintVersion: String = libs.versions.ktlint.get()

spotless {
    kotlinGradle {
        target("*.gradle.kts")
        ktlint(ktlintVersion)
    }
}

// The version of the Kotlin part of rustls-platform-verifier must be the version of its crate
// rustls-platform-verifier-android in Cargo.lock (the crate's README, "Gradle Setup"). The catalog names it without a
// version, and each module resolves it to this one.
abstract class RustlsVerifierVersion : ValueSource<String, RustlsVerifierVersion.Params> {
    interface Params : ValueSourceParameters {
        val lockFile: RegularFileProperty
    }

    override fun obtain(): String {
        val lines =
            parameters.lockFile
                .get()
                .asFile
                .readLines()
        val at = lines.indexOfFirst { it.trim() == "name = \"rustls-platform-verifier-android\"" }
        check(at >= 0) { "rustls-platform-verifier-android is not in Cargo.lock" }
        return lines
            .drop(at + 1)
            .first { it.trimStart().startsWith("version = ") }
            .substringAfter('"')
            .substringBefore('"')
    }
}

val rustlsVerifierVersion =
    providers.of(RustlsVerifierVersion::class.java) {
        parameters.lockFile.set(layout.projectDirectory.file("../../Cargo.lock"))
    }

subprojects {
    configurations.configureEach {
        resolutionStrategy.eachDependency {
            if (requested.group == "org.rustls" && requested.name == "rustls-platform-verifier") {
                useVersion(rustlsVerifierVersion.get())
                because("the Kotlin part must be the version of the crate in Cargo.lock")
            }
        }
    }

    apply(plugin = "com.diffplug.spotless")
    apply(plugin = "io.gitlab.arturbosch.detekt")

    extensions.configure<SpotlessExtension> {
        kotlin {
            target("src/**/*.kt")
            ktlint(ktlintVersion)
        }
        kotlinGradle {
            target("*.gradle.kts")
            ktlint(ktlintVersion)
        }
    }

    extensions.configure<DetektExtension> {
        buildUponDefaultConfig = true
        config.setFrom(rootProject.file("config/detekt/detekt.yml"))
        source.setFrom(listOf("main", "test", "androidTest").map { "src/$it/kotlin" })
    }

    dependencies {
        add("detektPlugins", rootProject.libs.compose.rules.detekt)
    }

    val onCi = providers.environmentVariable("CI").isPresent
    tasks.withType<Test>().configureEach {
        timeout.set(Duration.ofMinutes(15))
        testLogging {
            val always = listOf(TestLogEvent.FAILED, TestLogEvent.SKIPPED)
            events = (if (onCi) always + listOf(TestLogEvent.STARTED, TestLogEvent.PASSED) else always).toSet()
            exceptionFormat = TestExceptionFormat.FULL
        }
    }
}
