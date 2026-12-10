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

val lynxVersion = "0.0.1-fb3beae2"
val repositoryRoot = rootDir.parentFile.parentFile.parentFile

allprojects {
    repositories {
        maven {
            url = uri(
                repositoryRoot.resolve(
                    "third_party/lynx/platform/android/build/release/$lynxVersion"
                )
            )
        }
        maven {
            url = uri("https://central.sonatype.com/repository/maven-snapshots/")
        }
        google()
        mavenCentral()
    }
}

extra["lynxVersion"] = lynxVersion
