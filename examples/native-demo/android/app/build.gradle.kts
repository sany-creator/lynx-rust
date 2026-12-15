plugins {
    id("com.android.application")
    kotlin("android")
}

val repositoryRoot = rootProject.projectDir.parentFile.parentFile.parentFile
buildDir = repositoryRoot.resolve("target/android-build/native-demo-app")

android {
    namespace = "com.lynx.rust.nativedemo"
    compileSdkVersion(33)
    buildToolsVersion = "33.0.1"

    defaultConfig {
        applicationId = "com.lynx.rust.nativedemo"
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
            jniLibs.srcDirs(repositoryRoot.resolve("target/android-libs/native-demo"))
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

dependencies {
    val lynxVersion: String by rootProject.extra
    implementation("org.lynxsdk.lynx:lynx:$lynxVersion")
    implementation("com.google.code.gson:gson:2.8.5")
    implementation("com.squareup.okhttp3:okhttp:3.12.13")
}
