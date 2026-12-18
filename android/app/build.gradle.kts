plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

// Version kommt beim Release aus Cargo.toml (-PvaultVersion=0.3.5).
val vaultVersion = (findProperty("vaultVersion") as String?) ?: "0.0.0"
val vaultCode = vaultVersion.split(".").map { it.toIntOrNull() ?: 0 }.let { (a, b, c) -> a * 10000 + b * 100 + c }.coerceAtLeast(1)

android {
    namespace = "com.nexorahost.nexoravault"
    compileSdk = 36
    buildToolsVersion = "36.0.0"

    defaultConfig {
        applicationId = "com.nexorahost.nexoravault"
        minSdk = 29
        targetSdk = 36
        versionCode = vaultCode
        versionName = vaultVersion
    }

    // Signierschlüssel nur aus der Umgebung (GitHub-Secret), nie im Repository.
    val keystore = System.getenv("NV_KEYSTORE")
    if (keystore != null) {
        signingConfigs {
            create("release") {
                storeFile = file(keystore)
                storeType = "pkcs12"
                storePassword = System.getenv("NV_KEYSTORE_PASSWORD")
                keyAlias = "nexoravault"
                keyPassword = System.getenv("NV_KEYSTORE_PASSWORD")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            if (keystore != null) signingConfig = signingConfigs.getByName("release")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions {
        jvmTarget = "17"
    }
    dependenciesInfo {
        // Kein verschlüsselter Abhängigkeits-Block von Google im APK (F-Droid/Obtainium-freundlich).
        includeInApk = false
        includeInBundle = false
    }
}

dependencies {
    implementation("androidx.core:core:1.13.1")
    implementation("androidx.activity:activity:1.9.3")
    // Kamera für den eigenen Scanner (keine Google-Dienste nötig)
    implementation("androidx.camera:camera-camera2:1.4.1")
    implementation("androidx.camera:camera-lifecycle:1.4.1")
    implementation("androidx.camera:camera-view:1.4.1")
    testImplementation("junit:junit:4.13.2")
}
