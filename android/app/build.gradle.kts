plugins {
	id("com.android.application")
	id("org.jetbrains.kotlin.android")
	id("org.jetbrains.kotlin.plugin.compose")
}

val AppVersion = Regex("(?m)^version = \"(.+)\"").find(rootDir.parentFile.resolve("Cargo.toml").readText())!!.groupValues[1]
val Numbers = AppVersion.substringBefore('-').split('.').map(String::toInt)
val Beta = AppVersion.substringAfter("beta.", "99").toInt()
val KeyFile = System.getenv("FOLDWICK_KEYSTORE")

android {
	namespace = "app.foldwick"
	compileSdk = 36

	defaultConfig {
		applicationId = "app.foldwick"
		minSdk = 26
		targetSdk = 36
		versionCode = ((Numbers[0] * 100 + Numbers[1]) * 100 + Numbers[2]) * 100 + Beta
		versionName = AppVersion
		testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
	}

	signingConfigs {
		if (!KeyFile.isNullOrEmpty()) {
			create("release") {
				storeFile = file(KeyFile)
				storePassword = System.getenv("FOLDWICK_KEYSTORE_PASSWORD")
				keyAlias = "foldwick"
				keyPassword = System.getenv("FOLDWICK_KEYSTORE_PASSWORD")
			}
		}
	}

	buildTypes {
		release {
			isMinifyEnabled = true
			isShrinkResources = true
			proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
			signingConfig = signingConfigs.findByName("release") ?: signingConfigs.getByName("debug")
		}
	}

	compileOptions {
		sourceCompatibility = JavaVersion.VERSION_17
		targetCompatibility = JavaVersion.VERSION_17
	}

	buildFeatures {
		compose = true
	}
}

kotlin {
	compilerOptions {
		jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
	}
}

dependencies {
	implementation(platform("androidx.compose:compose-bom:2025.09.01"))
	implementation("androidx.compose.material3:material3")
	implementation("androidx.compose.material:material-icons-extended")
	implementation("androidx.activity:activity-compose:1.11.0")
	implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.9.4")
	implementation("androidx.core:core-ktx:1.17.0")

	androidTestImplementation(platform("androidx.compose:compose-bom:2025.09.01"))
	androidTestImplementation("androidx.compose.ui:ui-test-junit4")
	androidTestImplementation("androidx.test:runner:1.7.0")
	androidTestImplementation("androidx.test.ext:junit:1.3.0")
	debugImplementation("androidx.compose.ui:ui-test-manifest")
}
