# Android

The game as an Android library, `libctr.so`, for a GameActivity app to load.

## Building the library

Once:

```sh
rustup target add aarch64-linux-android
cargo install cargo-ndk
# The NDK (Android Studio's SDK Manager, or `sdkmanager "ndk;<version>"`), and:
export ANDROID_NDK_HOME=$ANDROID_HOME/ndk/<version>
```

Then:

```sh
cargo ndk -t arm64-v8a -P 26 build -p ctr-android --release
cp ../../target/aarch64-linux-android/release/libctr.so app/src/main/jniLibs/arm64-v8a/
```

(`just android-lib`.) Not `cargo ndk -o`: it copies every `.so` built, and iroh makes cdylibs of its own.

API 26 (Android 8) at least: the sound is AAudio (`cpal`), which is not in the older ones. The app's
`minSdk` is 26 too.

## The app

This folder is also the Gradle project: a GameActivity (`MainActivity.java`) that loads `libctr.so`.
It needs a JDK 17 (`JAVA_HOME`) and the SDK (`ANDROID_HOME`); the SDK packages it lacks it fetches
itself once their licences are accepted (`sdkmanager --licenses`). The Justfile's `android-*`
recipes: `android-run` builds, installs and starts it (the first run needs a system Gradle, for
`gradlew`).

`androidx.games:games-activity` must be the version that the `android-activity` crate's C glue is
of (its README says which): Bevy's next `android-activity` may need it raised.

## The disc image

There is no picker yet: the first `.bin`/`.iso`/`.chd` in the app's folder that is a CTR (USA)
disc is used, and only on the first start, while the game's files are made from it:

```sh
adb push ctr-u.bin /sdcard/Android/data/<package>/files/
```

The settings, `crash.log` and the files made from the disc are in that folder too.
