plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

val ksPath = System.getenv("IRONPAD_KEYSTORE")
val ksPass = System.getenv("IRONPAD_KEYSTORE_PASSWORD")

android {
    namespace = "com.nim4a.ironpad"
    compileSdk = 34

    defaultConfig {
        applicationId = "com.nim4a.ironpad"
        minSdk = 24
        targetSdk = 34
        versionCode = 31
        versionName = "0.6.2"
    }

    signingConfigs {
        create("release") {
            if (ksPath != null && ksPass != null) {
                storeFile = file(ksPath)
                storePassword = ksPass
                keyAlias = "ironpad"
                keyPassword = ksPass
                storeType = "pkcs12"
            }
        }
    }

    buildTypes {
        release {
            if (ksPath != null && ksPass != null) signingConfig = signingConfigs.getByName("release")
            isMinifyEnabled = false
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions {
        jvmTarget = "17"
    }
    buildFeatures {
        viewBinding = false
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.13.1")
    implementation("androidx.appcompat:appcompat:1.7.0")
    implementation("com.google.android.material:material:1.12.0")
    implementation("androidx.activity:activity-ktx:1.9.2")
}
