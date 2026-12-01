# Summit for Android (developer build)

Kotlin shell around the Rust node, with the Zenith UI in a WebView. Spec:
`../docs/ANDROID-APP.md`. Open work: `../docs/ANDROID-APP-WORKPLAN.md`.
Evidence log: `../ANDROID-PROGRESS.md`.

## Build, test, install

Toolchain: JDK 17, Gradle 9.3.1 (checksum-pinned wrapper), Android Gradle
Plugin 9.1.1, compile/target SDK 37 (`platforms;android-37.0`), build-tools
36.0.0, NDK 28.2.13676358, Rust per `../rust-toolchain.toml` with the
`aarch64-linux-android` target, Node 22 for Zenith.

    export JAVA_HOME=<jdk17> ANDROID_HOME=<sdk>
    cd android
    ./gradlew :app:testDebugUnitTest :app:assembleDebug     # JVM tests + APK
    ./gradlew :app:connectedDebugAndroidTest                # device tests; uninstalls the app afterwards
    adb install -r app/build/outputs/apk/debug/app-debug.apk

The build compiles `crates/summit-jni` (`../scripts/build-android-jni.sh`,
arm64 only, 16 KiB page alignment) and Zenith
(`../scripts/build-android-zenith.sh`, which fails if the bundle references
any remote URL) into generated source directories. Count executed device
tests from `app/build/outputs/androidTest-results/connected/**/*.xml`; a
"BUILD SUCCESSFUL" with 0 tests is a failure.

## How it fits together

- `NodeService` (foreground, `connectedDevice`) owns a `NodeController`
  that serializes Stopped -> WaitingForLink -> Starting -> Running ->
  Stopping (`Lifecycle.kt`). `WifiLinks` picks a Wi-Fi network and its
  interface and holds the multicast lock while running.
- `org.summit.mobile.NativeBridge` is the JNI surface
  (`../crates/summit-jni/README.md`): `start/poll/cancel/stopAndJoin` for one
  node generation, plus typed operations (status, peers, trust list/pending,
  trust, block, messages, send message, files) that run in-process against
  the node's authenticated API router (`summit_api::MobileControl`). No port
  or token leaves native code.
- `NodeOps`/`NativeNodeOps` gate operations on the active generation and run
  them on the service executor. `MobileWebView` serves bundled assets at
  `https://summit.invalid`, accepts only typed messages from that main frame
  and maps them through `RoutedMobileOperations`/`NativeApiTransport`.
  Compute, generic requests, URLs and file sending are rejected.

## Verified on hardware (Galaxy S21, Android 11)

Install and launch; Start sharing; desktop discovery and a live session;
trust after comparing full keys; directed messages both ways in the app. Not
verified: Wi-Fi loss/reconnect, screen-off, Stop/process-death recovery,
files, 16 KiB-page devices, phone to phone. See the work plan for UI and file
work, and for the Direct mode proposal (no router).
