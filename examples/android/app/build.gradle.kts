plugins {
    id("com.android.application")
    kotlin("android")
}

val repositoryRoot = rootProject.projectDir.parentFile.parentFile
buildDir = repositoryRoot.resolve("target/android-build/app")

val stagedJniDir = buildDir.resolve("generated/lynxJniLibs")
val stagedAssetsDir = buildDir.resolve("generated/lynxAssets")

val stageAndroidRustArtifacts by tasks.registering {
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

        val primjsJniDirs = listOf(
            repositoryRoot.resolve(".deps/lynx-sdk/current/android/jniLibs/arm64-v8a"),
            repositoryRoot.resolve(
                "third_party/lynx/platform/android/lynx_android/build/jniLibs/primjs/jni/arm64-v8a"
            ),
        )
        listOf("libquick.so", "libnapi.so").forEach { libName ->
            val src = primjsJniDirs.map { it.resolve(libName) }.firstOrNull { it.isFile }
            if (src != null) {
                src.copyTo(stagedJniDir.resolve("arm64-v8a/$libName"), overwrite = true)
            }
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
    namespace = "com.yew.lynx.example"
    compileSdkVersion(33)
    buildToolsVersion = "33.0.1"
    defaultConfig {
        applicationId = "com.yew.lynx.example"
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
