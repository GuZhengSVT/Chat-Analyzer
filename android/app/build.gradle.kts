plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.kotlin.plugin.serialization")
}

val ndkRelease = "28.2.13676358"

android {
    namespace = "com.guzhengsvt.chatanalyzer"
    compileSdk { version = release(37) { minorApiLevel = 2 } }
    buildToolsVersion = "36.0.0"
    ndkVersion = ndkRelease

    defaultConfig {
        applicationId = "com.guzhengsvt.chatanalyzer"
        minSdk = 29
        targetSdk = 36
        versionCode = 5
        versionName = "0.1.4"
        ndk { abiFilters.add("arm64-v8a") }
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    buildTypes { debug { applicationIdSuffix = ".debug" } }
    buildFeatures { compose = true }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencyLocking { lockAllConfigurations() }

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.09.00"))
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.lifecycle:lifecycle-viewmodel-ktx:2.10.0")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.13.0")
    implementation("net.java.dev.jna:jna:5.18.1@aar")
    implementation("org.commonmark:commonmark:0.24.0")
    implementation("org.commonmark:commonmark-ext-gfm-tables:0.24.0")
    androidTestImplementation(platform("androidx.compose:compose-bom:2026.09.00"))
    androidTestImplementation("androidx.compose.ui:ui-test-junit4")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
    androidTestImplementation("androidx.test:runner:1.7.0")
    debugImplementation("androidx.compose.ui:ui-test-manifest")
}

val workspaceDirectory = rootProject.layout.projectDirectory.dir("..")
android.sourceSets.getByName("androidTest").assets.srcDir(workspaceDirectory.dir("fixtures/mock"))
val rustSourceFiles = files(workspaceDirectory.file("Cargo.toml"), workspaceDirectory.file("Cargo.lock"),
    workspaceDirectory.file("rust-toolchain.toml"), workspaceDirectory.dir("crates"),
    workspaceDirectory.dir("assets"), workspaceDirectory.dir("fixtures/mock"),
    workspaceDirectory.file("scripts/build-rust-android.sh"))
val generateRustBindings = tasks.register<GenerateBindings>("generateRustBindings") {
    repositoryRoot.set(workspaceDirectory)
    sourceFiles.from(rustSourceFiles)
    outputDirectory.set(layout.buildDirectory.dir("generated/uniffi/kotlin"))
}

androidComponents.onVariants { variant ->
    variant.sources.kotlin?.addGeneratedSourceDirectory(generateRustBindings, GenerateBindings::outputDirectory)
    val output = layout.buildDirectory.dir("generated/rustJni/${variant.name}")
    val nativeTask = tasks.register<BuildRust>("build${variant.name.replaceFirstChar(Char::uppercaseChar)}Rust") {
        repositoryRoot.set(workspaceDirectory)
        profile.set(if (variant.buildType == "release") "release" else "debug")
        sdkDirectory.set(androidComponents.sdkComponents.sdkDirectory)
        ndkVersion.set(ndkRelease)
        outputDirectory.set(output)
        sourceFiles.from(rustSourceFiles)
    }
    variant.sources.jniLibs?.addGeneratedSourceDirectory(nativeTask, BuildRust::outputDirectory)
}

abstract class BuildRust @Inject constructor(
    private val execOperations: org.gradle.process.ExecOperations,
) : DefaultTask() {
    @get:Internal abstract val repositoryRoot: DirectoryProperty
    @get:Internal abstract val sdkDirectory: DirectoryProperty
    @get:Input abstract val profile: Property<String>
    @get:Input abstract val ndkVersion: Property<String>
    @get:InputFiles @get:PathSensitive(PathSensitivity.RELATIVE) abstract val sourceFiles: ConfigurableFileCollection
    @get:OutputDirectory abstract val outputDirectory: DirectoryProperty

    @TaskAction
    fun build() {
        execOperations.exec {
            workingDir(repositoryRoot.get().asFile)
            environment("ANDROID_HOME", sdkDirectory.get().asFile)
            environment("ANDROID_NDK_HOME", sdkDirectory.get().dir("ndk/${ndkVersion.get()}").asFile)
            commandLine("bash", repositoryRoot.get().file("scripts/build-rust-android.sh").asFile, profile.get(), outputDirectory.get().asFile)
        }
    }
}


abstract class GenerateBindings @Inject constructor(
    private val execOperations: org.gradle.process.ExecOperations,
) : DefaultTask() {
    @get:Internal abstract val repositoryRoot: DirectoryProperty
    @get:InputFiles @get:PathSensitive(PathSensitivity.RELATIVE) abstract val sourceFiles: ConfigurableFileCollection
    @get:OutputDirectory abstract val outputDirectory: DirectoryProperty

    @TaskAction
    fun generate() {
        execOperations.exec {
            workingDir(repositoryRoot.get().asFile)
            commandLine("bash", repositoryRoot.get().file("scripts/build-rust-android.sh").asFile, "bindings", outputDirectory.get().asFile)
        }
    }
}
