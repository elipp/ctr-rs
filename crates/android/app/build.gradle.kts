import java.util.Properties

plugins {
    id("com.android.application")
}

android {
    // The Justfile's `android_package` too.
    namespace = "elipp.ctr_rs"
    compileSdk = 36
    // The NDK that `cargo ndk` builds `libctr.so` with, which also strips its symbols here (about
    // half its size); unstripped it stays in `build/intermediates/merged_native_libs`. Without
    // it, Gradle looks for its own default NDK version in the SDK, and packages the library as is.
    // The version must be the path's too, or Gradle refuses it: read from the NDK itself.
    System.getenv("ANDROID_NDK_HOME")?.let { ndk ->
        ndkPath = ndk
        val properties = Properties()
        file("$ndk/source.properties").inputStream().use { properties.load(it) }
        ndkVersion = properties.getProperty("Pkg.Revision")
    }

    defaultConfig {
        applicationId = "elipp.ctr_rs"
        // AAudio, which `cpal` plays through, is from 26 on.
        minSdk = 26
        targetSdk = 36
        versionCode = 1
        versionName = "0.1"
        ndk {
            abiFilters += "arm64-v8a"
        }
    }

    // Compressed in the APK (about a third of its size), at the cost of the install unpacking it
    // to disk: stored, as is the default from minSdk 23 on, it's mapped straight from the APK.
    packaging {
        jniLibs {
            useLegacyPackaging = true
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

// `ctr_logo`, the launcher icon's foreground, is the client's `icon.png`: one file for every platform.
abstract class LauncherLogo : DefaultTask() {
    @get:InputFile
    abstract val png: RegularFileProperty

    @get:OutputDirectory
    abstract val res: DirectoryProperty

    @TaskAction
    fun copy() {
        png.get().asFile.copyTo(res.get().file("drawable-nodpi/ctr_logo.png").asFile, overwrite = true)
    }
}

val launcherLogo = tasks.register<LauncherLogo>("launcherLogo") {
    png.set(layout.projectDirectory.file("../../client/icon.png"))
}

androidComponents {
    onVariants { variant ->
        variant.sources.res?.addGeneratedSourceDirectory(launcherLogo, LauncherLogo::res)
    }
}

dependencies {
    // One Kotlin for all: the libraries pull 1.8's stdlib, which has the jdk7/jdk8 parts in it, and
    // also 1.6's separate jdk7/jdk8 jars, whose classes would then be there twice.
    implementation(platform("org.jetbrains.kotlin:kotlin-bom:1.8.22"))
    implementation("androidx.appcompat:appcompat:1.7.1")
    // The version that the `android-activity` crate's C glue is of (its README): they must match.
    implementation("androidx.games:games-activity:4.4.0")
}
