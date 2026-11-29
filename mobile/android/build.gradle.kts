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

subprojects {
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
