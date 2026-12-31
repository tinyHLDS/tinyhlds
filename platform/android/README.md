# tinyhlds for Android

A Gradle library module (`com.tinyhlds`, minSdk 26, arm64-v8a) that runs a tinyhlds
server inside an app's process, through the C ABI in `include/tinyhlds.h`.

It ships no game data. The app copies a game folder (for example `cstrike` with its
`maps/`) to its own storage and passes that path in the config.

## Build

Needs the Rust toolchain from `rust-toolchain.toml`, an Android NDK, JDK 17, the
Android SDK and Gradle 8.9 or newer. There is no Gradle wrapper in the repo.

```sh
rustup target add aarch64-linux-android
export ANDROID_NDK_HOME=/path/to/ndk
platform/android/build_rust.sh        # builds src/main/jniLibs/arm64-v8a/libtinyhlds_ffi.so
cd platform/android && gradle assembleDebug   # builds the AAR in build/outputs/aar/
```

The manual workflow `.github/workflows/android.yml` runs the same steps.

## Use

Directly, from any thread:

```kotlin
val server = TinyHlds.start("""{"game": "$gameDir", "map": "de_dust2", "port": 27015}""") { level, line ->
    Log.i("tinyhlds", line)
}
server.command("sv_gravity 400")   // any console line; output comes to the callback
server.stop()
```

The callback runs on the server's threads; do not call `command` or `stop` from it.

As a foreground service, which keeps the server running while the app is in the
background:

```kotlin
context.startForegroundService(TinyHldsService.startIntent(context, configJson))
context.startService(TinyHldsService.commandIntent(context, "changelevel de_aztec"))
context.startService(TinyHldsService.stopIntent(context))
```

The library's manifest adds the service and the `INTERNET`, `FOREGROUND_SERVICE`,
`FOREGROUND_SERVICE_SPECIAL_USE` and `POST_NOTIFICATIONS` permissions. On Android 13
and newer the app must ask for `POST_NOTIFICATIONS` to show the notification. The
service type is `specialUse`; an app on Google Play has to justify it in its listing.
Server output goes to logcat under the tag `tinyhlds`.
