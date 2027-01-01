plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

val asteruneVersion: String = (project.findProperty("asteruneVersion") as String?) ?: "0.0.0-ide"
val asteruneVersionCode: Int = (project.findProperty("asteruneVersionCode") as String?)?.toInt() ?: 1

android {
    namespace = "com.asterune.bridge"
    compileSdk = 37
    ndkVersion = "29.0.14206865"

    defaultConfig {
        applicationId = "com.asterune.bridge"
        minSdk = 29
        targetSdk = 37
        versionCode = asteruneVersionCode
        versionName = asteruneVersion
        ndk {
            abiFilters += listOf("arm64-v8a", "x86_64")
        }
    }

    flavorDimensions += "app"
    productFlavors {
        create("bridge") {
            dimension = "app"
            resValue("string", "app_name", "Asterune Bridge")
        }
        create("player") {
            dimension = "app"
            applicationId = (project.findProperty("playerAppId") as String?) ?: "com.asterune.game"
            versionName = (project.findProperty("playerVersion") as String?) ?: "1.0.0"
            resValue("string", "app_name", (project.findProperty("playerName") as String?) ?: "Asterune Game")
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.getByName("debug")
        }
    }

    buildFeatures {
        compose = true
        buildConfig = true
        resValues = true
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    packaging {
        jniLibs {
            useLegacyPackaging = false
        }
    }
}

dependencies {
    val composeBom = platform("androidx.compose:compose-bom:2026.09.00")
    implementation(composeBom)
    implementation("androidx.core:core-ktx:1.19.1")
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.11.0")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.11.0")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-tooling-preview")
    debugImplementation("androidx.compose.ui:ui-tooling")
}
