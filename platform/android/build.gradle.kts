import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.library") version "8.7.3"
    id("org.jetbrains.kotlin.android") version "2.0.21"
}

android {
    namespace = "com.tinyhlds"
    compileSdk = 35
    // The NDK build_rust.sh linked the library with, when set.
    System.getenv("ANDROID_NDK_HOME")?.let { home ->
        ndkPath = home
        // Gradle refuses an NDK whose version is not the one named here.
        ndkVersion = file("$home/source.properties").readLines()
            .first { it.startsWith("Pkg.Revision") }.substringAfter("=").trim()
    }

    defaultConfig {
        minSdk = 26
        ndk { abiFilters += "arm64-v8a" }
        consumerProguardFiles("consumer-rules.pro")
    }

    externalNativeBuild {
        cmake { path = file("src/main/cpp/CMakeLists.txt") }
    }

    // build_rust.sh puts libtinyhlds_ffi.so in jniLibs, and the shim's CMake target
    // imports the same file; pack it once.
    packaging {
        jniLibs { pickFirsts += "**/libtinyhlds_ffi.so" }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

kotlin {
    compilerOptions { jvmTarget.set(JvmTarget.JVM_17) }
}
