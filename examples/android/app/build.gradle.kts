import java.util.Properties

plugins {
    id("com.android.application")
    kotlin("android")
}

val repositoryRoot = rootProject.projectDir.parentFile.parentFile
buildDir = repositoryRoot.resolve("target/android-build/app")

val stagedJniDir = buildDir.resolve("generated/lynxJniLibs")
val stagedAssetsDir = buildDir.resolve("generated/lynxAssets")

val truthyValues = setOf("1", "true", "TRUE", "yes", "YES")
val skipCargoBuild = (project.findProperty("skipCargoBuild")?.toString() in truthyValues) ||
    (System.getenv("LYNX_SKIP_CARGO_BUILD") in truthyValues)

fun resolveAndroidNdkDir(): File? {
    val localProps = Properties().apply {
        rootProject.file("local.properties").takeIf(File::isFile)?.inputStream()?.use(::load)
    }
    val explicit = sequenceOf(
        System.getenv("ANDROID_NDK_HOME"),
        System.getenv("ANDROID_NDK_ROOT"),
        localProps.getProperty("ndk.dir"),
    )
        .filterNotNull()
        .map(String::trim)
        .filter(String::isNotEmpty)
        .map(::File)
        .firstOrNull { it.resolve("build/cmake/android.toolchain.cmake").isFile }
    if (explicit != null) return explicit

    val sdkRoot = sequenceOf(
        System.getenv("ANDROID_HOME"),
        System.getenv("ANDROID_SDK_ROOT"),
        localProps.getProperty("sdk.dir"),
    )
        .filterNotNull()
        .map(String::trim)
        .filter(String::isNotEmpty)
        .map(::File)
        .firstOrNull(File::isDirectory)
        ?: return null

    return sdkRoot.resolve("ndk")
        .listFiles()
        ?.filter { it.isDirectory && it.resolve("build/cmake/android.toolchain.cmake").isFile }
        ?.maxByOrNull { it.name }
}

fun findNdkPrebuiltBinDir(ndkDir: File): File? {
    val prebuiltRoot = ndkDir.resolve("toolchains/llvm/prebuilt")
    val hostTag = System.getenv("ANDROID_NDK_HOST_TAG")?.trim()?.takeIf(String::isNotEmpty)
    if (hostTag != null) {
        val candidate = prebuiltRoot.resolve("$hostTag/bin")
        if (candidate.isDirectory) return candidate
    }
    return prebuiltRoot.listFiles()
        ?.map { it.resolve("bin") }
        ?.firstOrNull { it.resolve("aarch64-linux-android24-clang").isFile }
}

val buildAndroidRustArtifacts by tasks.registering {
    onlyIf { !skipCargoBuild }
    doLast {
        val cargoExecutable: String by rootProject.extra
        val cargoFile = File(cargoExecutable)
        check(cargoFile.isFile && cargoFile.canExecute()) {
            "Cargo executable not found at $cargoExecutable; set cargo.path in local.properties or add cargo to PATH"
        }

        fun runCargo(args: List<String>, extraEnv: Map<String, String> = emptyMap()) {
            logger.lifecycle("==> Running: $cargoExecutable ${args.joinToString(" ")}")
            val pb = ProcessBuilder(listOf(cargoExecutable) + args)
                .directory(repositoryRoot)
                .inheritIO()
            pb.environment().putAll(extraEnv)
            val exitCode = pb.start().waitFor()
            if (exitCode != 0) {
                throw GradleException(
                    "Cargo command failed (exit $exitCode): $cargoExecutable ${args.joinToString(" ")}"
                )
            }
        }

        runCargo(
            listOf(
                "build",
                "-p",
                "lynx-dioxus-calculator",
                "--target",
                "wasm32-unknown-unknown",
                "--release",
            )
        )

        val ndkDir = resolveAndroidNdkDir()
            ?: throw GradleException(
                "Android NDK not found. Set ANDROID_NDK_HOME to an NDK r23+ installation (e.g. 25.2.9519653)."
            )
        val ndkBinDir = findNdkPrebuiltBinDir(ndkDir)
            ?: throw GradleException(
                "aarch64-linux-android24-clang not found under ${ndkDir.absolutePath}/toolchains/llvm/prebuilt"
            )
        val clang = ndkBinDir.resolve("aarch64-linux-android24-clang").absolutePath
        val llvmAr = ndkBinDir.resolve("llvm-ar")

        val androidEnv = mutableMapOf<String, String>()
        if (System.getenv("ANDROID_NDK_HOME").isNullOrBlank()) {
            androidEnv["ANDROID_NDK_HOME"] = ndkDir.absolutePath
        }
        if (System.getenv("CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER").isNullOrBlank()) {
            androidEnv["CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER"] = clang
        }
        if (System.getenv("CC_aarch64_linux_android").isNullOrBlank()) {
            androidEnv["CC_aarch64_linux_android"] = clang
        }
        if (System.getenv("AR_aarch64_linux_android").isNullOrBlank() && llvmAr.isFile) {
            androidEnv["AR_aarch64_linux_android"] = llvmAr.absolutePath
        }

        runCargo(
            listOf(
                "build",
                "-p",
                "lynx-android-bridge",
                "--target",
                "aarch64-linux-android",
                "--release",
            ),
            androidEnv,
        )
    }
}

val stageAndroidRustArtifacts by tasks.registering {
    dependsOn(buildAndroidRustArtifacts)
    doLast {
        val soSrc = repositoryRoot.resolve(
            "target/aarch64-linux-android/release/liblynx_android_bridge.so"
        )
        check(soSrc.isFile) {
            "Missing ${soSrc.absolutePath}; build `lynx-android-bridge` for aarch64-linux-android first"
        }
        val soDst = stagedJniDir.resolve("arm64-v8a/liblynx_android_bridge.so")
        soDst.parentFile.mkdirs()
        soSrc.copyTo(soDst, overwrite = true)

        val prebuiltAndroidSdkDir = rootProject.extra["prebuiltAndroidSdkDir"] as File
        val primjsJniDirs = listOf(
            prebuiltAndroidSdkDir.resolve("jniLibs/arm64-v8a"),
            repositoryRoot.resolve(".deps/lynx-sdk/current/android/jniLibs/arm64-v8a"),
            repositoryRoot.resolve(
                "third_party/lynx/platform/android/lynx_android/build/jniLibs/primjs/jni/arm64-v8a"
            ),
        )
        val libName = "libquick.so"
        val src = primjsJniDirs.map { it.resolve(libName) }.firstOrNull { it.isFile }
        if (src != null) {
            src.copyTo(stagedJniDir.resolve("arm64-v8a/$libName"), overwrite = true)
        }

        val wasmSrc = repositoryRoot.resolve(
            "target/wasm32-unknown-unknown/release/lynx_dioxus_calculator.wasm"
        )
        check(wasmSrc.isFile) {
            "Missing ${wasmSrc.absolutePath}; build `lynx-dioxus-calculator` for wasm32-unknown-unknown first"
        }
        val wasmDst = stagedAssetsDir.resolve("calculator.wasm")
        wasmDst.parentFile.mkdirs()
        wasmSrc.copyTo(wasmDst, overwrite = true)
    }
}

android {
    namespace = "com.lynx.rust.example"
    compileSdkVersion(33)
    buildToolsVersion = "33.0.1"
    defaultConfig {
        applicationId = "com.lynx.rust.example"
        minSdkVersion(24)
        targetSdkVersion(33)
        versionCode = 1
        versionName = "1.0"
        ndk {
            abiFilters.add("arm64-v8a")
        }
    }

    sourceSets {
        getByName("main") {
            jniLibs.srcDir(stagedJniDir)
            assets.srcDir(stagedAssetsDir)
        }
    }

    buildTypes {
        getByName("release") {
            isMinifyEnabled = false
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_1_8
        targetCompatibility = JavaVersion.VERSION_1_8
    }
    kotlinOptions {
        jvmTarget = "1.8"
    }
}

tasks.named("preBuild") {
    dependsOn(stageAndroidRustArtifacts)
}

dependencies {
    val lynxVersion: String by rootProject.extra
    implementation("org.lynxsdk.lynx:lynx-native-renderer:$lynxVersion")
}
