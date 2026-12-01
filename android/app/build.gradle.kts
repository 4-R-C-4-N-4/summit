plugins {
    id("com.android.application")
}

val repoRoot = rootProject.projectDir.parentFile
val nativeOutput = layout.buildDirectory.dir("generated/summitJni")
val zenithOutput = layout.buildDirectory.dir("generated/zenithAssets")

val buildSummitJni by tasks.registering(Exec::class) {
    workingDir(repoRoot)
    commandLine("bash", "scripts/build-android-jni.sh", nativeOutput.get().asFile.absolutePath)
    // Cargo tracks the full workspace and toolchain inputs itself.
    outputs.upToDateWhen { false }
}
val buildZenith by tasks.registering(Exec::class) {
    workingDir(repoRoot)
    commandLine("bash", "scripts/build-android-zenith.sh", zenithOutput.get().asFile.absolutePath)
    outputs.upToDateWhen { false }
}

android {
    namespace = "org.summit.android"
    compileSdk { version = release(37) }
    buildToolsVersion = "36.0.0"
    ndkVersion = "28.2.13676358"
    defaultConfig {
        applicationId = "org.summit.android"
        minSdk = 26
        targetSdk = 37
        versionCode = 1
        versionName = "0.1.0"
        ndk { abiFilters += "arm64-v8a" }
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }
    compileOptions { sourceCompatibility = JavaVersion.VERSION_17; targetCompatibility = JavaVersion.VERSION_17 }
}

abstract class SummitJniDirTask : DefaultTask() {
    @get:OutputDirectory
    abstract val outputDir: DirectoryProperty
}
abstract class ZenithAssetsDirTask : DefaultTask() {
    @get:OutputDirectory
    abstract val outputDir: DirectoryProperty
}

val summitJniDir = tasks.register<SummitJniDirTask>("summitJniDir") {
    dependsOn(buildSummitJni)
    outputDir.set(nativeOutput)
}
val zenithAssetsDir = tasks.register<ZenithAssetsDirTask>("zenithAssetsDir") {
    dependsOn(buildZenith)
    outputDir.set(zenithOutput)
}

androidComponents {
    onVariants { variant ->
        variant.sources.jniLibs?.addGeneratedSourceDirectory(summitJniDir, SummitJniDirTask::outputDir)
        variant.sources.assets?.addGeneratedSourceDirectory(zenithAssetsDir, ZenithAssetsDirTask::outputDir)
    }
}

dependencies {
    implementation("androidx.webkit:webkit:1.12.1")
    testImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test:runner:1.6.2")
    androidTestImplementation("androidx.test.ext:junit:1.2.1")
}
