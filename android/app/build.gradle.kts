// Payphone City for Android. The game is Rust: tools/android/build.sh builds
// libppc_android.so into jniLibs and stages the Windy City campaign as
// assets before running Gradle, so this project only packages them.

plugins {
    id("com.android.application")
}

// The workspace version (Cargo.toml) names this build.
val cargoVersion: String = run {
    val toml = rootProject.file("../Cargo.toml").readText()
    Regex("""(?m)^version\s*=\s*"([^"]+)"""").find(toml)?.groupValues?.get(1) ?: "0.0.0"
}

// major·10000 + minor·100 + patch: grows with every release.
val cargoVersionCode: Int = run {
    val parts = cargoVersion.substringBefore('-').split('.').map { it.toIntOrNull() ?: 0 }
    val (major, minor, patch) = (parts + listOf(0, 0, 0)).take(3)
    maxOf(1, major * 10000 + minor * 100 + patch)
}

// A release key, if this machine has one: kept out of the repository, in
// ~/.gradle/gradle.properties or the environment (PPC_RELEASE_STORE_FILE etc.).
fun secret(name: String): String? =
    (findProperty(name) as String?) ?: System.getenv(name)

android {
    namespace = "dev.hayton.payphonecity"
    compileSdk = 36

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    defaultConfig {
        applicationId = "dev.hayton.payphonecity"
        minSdk = 26
        targetSdk = 36
        versionCode = cargoVersionCode
        versionName = cargoVersion
        ndk {
            abiFilters += listOf("arm64-v8a", "x86_64")
        }
    }

    signingConfigs {
        val store = secret("PPC_RELEASE_STORE_FILE")
        if (store != null) {
            create("release") {
                storeFile = file(store)
                storePassword = secret("PPC_RELEASE_STORE_PASSWORD")
                keyAlias = secret("PPC_RELEASE_KEY_ALIAS")
                keyPassword = secret("PPC_RELEASE_KEY_PASSWORD")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            signingConfig = signingConfigs.findByName("release")
        }
    }

    sourceSets {
        getByName("main") {
            // Staged by tools/android/build.sh; both are build outputs.
            jniLibs.srcDir(layout.buildDirectory.dir("rust/jniLibs"))
            assets.srcDir(layout.buildDirectory.dir("rust/assets"))
        }
    }

    packaging {
        jniLibs {
            useLegacyPackaging = false
        }
    }

    androidResources {
        // The campaign's music is already compressed.
        noCompress += listOf("ogg")
    }
}
