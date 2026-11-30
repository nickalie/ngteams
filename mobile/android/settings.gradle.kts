pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
        // The Kotlin part of rustls-platform-verifier: the crate ships it only in this Maven repository on GitHub
        maven {
            url =
                uri(
                    "https://github.com/rustls/rustls-platform-verifier/raw/maven-archive/android-release-support/maven/",
                )
            content { includeGroup("org.rustls") }
        }
    }
}

rootProject.name = "ngteams-android"

include(":app", ":core")
