import java.util.Properties
import java.util.concurrent.TimeUnit

buildscript {
    repositories {
        google()
        mavenCentral()
    }
    dependencies {
        classpath("com.android.tools.build:gradle:7.4.2")
        classpath("org.jetbrains.kotlin:kotlin-gradle-plugin:1.8.22")
    }
}

// Keep the default in sync with `scripts/build-lynx-sdk.sh` (LYNX_MAVEN_VERSION).
val lynxVersion = providers.gradleProperty("lynxVersion").getOrElse("0.0.1-fb3beae2")
val repositoryRoot = rootDir.parentFile.parentFile
val localProperties = Properties().apply {
    rootDir.resolve("local.properties").takeIf(File::isFile)?.inputStream()?.use(::load)
}
val cargoExecutable = localProperties.getProperty("cargo.path")
    ?.trim()
    ?.takeIf(String::isNotEmpty)
    ?: System.getenv("PATH")
        .orEmpty()
        .split(File.pathSeparatorChar)
        .asSequence()
        .filter(String::isNotEmpty)
        .map { File(it, "cargo") }
        .firstOrNull { it.isFile && it.canExecute() }
        ?.absolutePath
    ?: File(System.getProperty("user.home"), ".cargo/bin/cargo").absolutePath

val localAndroidMavenDir = repositoryRoot.resolve(
    "third_party/lynx/platform/android/build/release/$lynxVersion"
)
val truthyEnv = setOf("1", "true", "TRUE", "yes", "YES")
val noAutoFetch = System.getenv("LYNX_SDK_NO_AUTO_FETCH") in truthyEnv
val inCi = System.getenv("CI") in truthyEnv
var prebuiltAndroidSdkDir = repositoryRoot.resolve(".deps/lynx-sdk/current/android")
if (!localAndroidMavenDir.isDirectory && !noAutoFetch && !inCi) {
    logger.lifecycle("==> Resolving prebuilt Android Lynx SDK via `cargo xtask fetch-sdk`...")
    val proc = ProcessBuilder(
        cargoExecutable,
        "xtask",
        "fetch-sdk",
        "--platform",
        "android",
        "--print-dir"
    )
        .directory(repositoryRoot)
        .redirectError(ProcessBuilder.Redirect.INHERIT)
        .start()
    val stdout = proc.inputStream.bufferedReader().readText().trim()
    val exitCode = proc.waitFor()
    if (exitCode != 0) {
        throw GradleException(
            "Auto-fetch of prebuilt Android Lynx SDK failed (exit $exitCode). " +
                "Run `cargo xtask fetch-sdk --platform android` manually or build locally."
        )
    }
    if (stdout.isNotEmpty()) {
        prebuiltAndroidSdkDir = File(stdout)
    }
}
val prebuiltAndroidMavenDir = prebuiltAndroidSdkDir.resolve("maven")

allprojects {
    repositories {
        if (prebuiltAndroidMavenDir.isDirectory) {
            maven {
                url = uri(prebuiltAndroidMavenDir)
            }
        }
        maven {
            url = uri(localAndroidMavenDir)
        }
        maven {
            url = uri(repositoryRoot.resolve(".deps/android/primjs-maven"))
        }
        google()
        mavenCentral()
    }

    configurations.all {
        resolutionStrategy {
            cacheChangingModulesFor(0, TimeUnit.SECONDS)
        }
    }
}

extra["lynxVersion"] = lynxVersion
extra["cargoExecutable"] = cargoExecutable
extra["prebuiltAndroidSdkDir"] = prebuiltAndroidSdkDir

tasks.register<Delete>("clean") {
    delete(rootProject.buildDir)
    delete(subprojects.map { it.buildDir })
}
