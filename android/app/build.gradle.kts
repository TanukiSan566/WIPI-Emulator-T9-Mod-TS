import java.util.Base64
import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

// 서명 설정은 keystore.properties(gitignore)에서 읽는다. 없으면 release도 debug 키로 서명(로컬 확인용).
val keystorePropsFile = rootProject.file("keystore.properties")
val keystoreProps = Properties().apply {
    if (keystorePropsFile.exists()) load(keystorePropsFile.inputStream())
}

android {
    // 2026-07-21 wie 명칭 제거: namespace/JNI 심볼도 com.parkjeongseop.wipi로 통일
    namespace = "com.parkjeongseop.wipi"
    compileSdk = 36
    // 必须和 build-apk.yml 里安装的 NDK 一致；不写的话 AGP 会另外下载默认版本，占满 CI 磁盘
    ndkVersion = "27.2.12479018"

    defaultConfig {
        applicationId = "com.parkjeongseop.wipi"
        minSdk = 26
        targetSdk = 36
        versionCode = 16  // 매 업로드 증가 필요
        versionName = "0.4.3"
        // 日志头里的构建编号（CI 传入），用来分辨测试包带了哪些补丁
        buildConfigField("String", "BUILD_ID", "\"${System.getenv("WIPI_BUILD_ID") ?: "local"}\"")
        // AAB는 ABI별로 자동 분할되므로 실기기(arm64-v8a) 슬라이스만 배포됨.
        // x86_64는 에뮬레이터용이라 Play 배포 AAB엔 불필요하지만, 둘 다 넣어도 무방(APK로 뽑을 때 편함).
        ndk {
            abiFilters += listOf("arm64-v8a", "x86_64")
        }
        // 本地翻译模型的原生库（llama.cpp）只编 arm64（真机）；Rust 库也只出 arm64
        externalNativeBuild {
            cmake {
                abiFilters += listOf("arm64-v8a")
            }
        }
    }

    externalNativeBuild {
        cmake {
            path = file("src/main/cpp/CMakeLists.txt")
            version = "3.22.1"
        }
    }

    signingConfigs {
        // 固定签名：debug 构建也用仓库里的 wipi-fixed.jks，这样每次 GitHub Actions 打出来的 APK
        // 签名都相同，可以直接覆盖安装（否则每次随机生成 debug 密钥，会报 INSTALL_FAILED_UPDATE_INCOMPATIBLE）
        getByName("debug") {
            // 密钥内容直接写在这里，构建时生成文件：仓库里缺少 .jks 也能编译，签名保持不变
            val key =
                "MIIKQAIBAzCCCeoGCSqGSIb3DQEHAaCCCdsEggnXMIIJ0zCCBaoGCSqGSIb3DQEHAaCCBZsEggWXMIIFkzCCBY8GCyqGSIb3DQEM" +
                "CgECoIIFQDCCBTwwZgYJKoZIhvcNAQUNMFkwOAYJKoZIhvcNAQUMMCsEFA4TguVhQVo9L3ykJgPWgnFDFSJYAgInEAIBIDAMBggq" +
                "hkiG9w0CCQUAMB0GCWCGSAFlAwQBKgQQUYaKktSxPpjL4LRfFKHx4ASCBNAYv6p55nchMtBN7sDheTDhUSYlZohwEMXVIGebCNIf" +
                "IU9lbjJ+YkE2I4tU46JLKuEb2mqBJcGOWFNR7eOFOXlnCg6KmLjsBANS2pLxjI1X5+dQirLzQ7C+ci3MjQ3RuFtKOxqCU5+KMFiP" +
                "9uqO364Y0jlZPZiwxn1eoFxPHbgnCo/lqm/t9VlYObxGCswbJ0Ga9GaZqhsPqGjvAJx6jAoYJ/oulb4zHNX9HmZeXO6ea4v58yYk" +
                "a7gvPj2+Z7GEe7CfLRw0b7fFXwbBsD8PdbFlwiLN0GT6lhHQ8JgvdPlNNqsVGde91wWg5NNn0TET+zkKg5UkRIvZEiHD90MPkwmv" +
                "2bxS/0hDQ6C5EVX8bHBCxEj8A0IGSSoSGHfe5z7HBAVAGdzBiWpII8QktKsyWPizr3GZnvck7J6OcvS4ILzD9RYQdiu13SfX6llW" +
                "axsG0PsSI6hNqM3iBm96JEEIT457KvflnmSCmpu27V1R1dJvGPVZGG9RqzkDyroe6d/RwGU3GxWP/Hu9nPxz/eSXrSRUHtWRkRMp" +
                "WxNGB9TbB7XJbtOn+mG7CRLzp9PuBa7bXdm7uACSlpHaKoDsN9vqkIx6+/WgSUnlcrCQKDAnvnkeU2dmfuxyG0n3qv64d4H/rmbk" +
                "pofjKhcoGYmVd1DyvMR6YU7dqlhSipoIp3mPAe6vVQyY5lu0R+Jlwx6HdQQgNSBprH7UOBebn3NAWqxOECWgSlTY9xxsJSmCdjfA" +
                "YS1ADKkkVPIfKFeJLzCMi3DAXkQJKzg0hWndEn1yVcaj+/7jea/+HEZWn7cq4Se8ucx2exdDB5LTlOoO78GDlaWhi4VmSDJ2tPvk" +
                "GD2z+2CcMzhN+jBP6RpV8GBbQmJnC4qQtMdFiDqi0YIlw/qnWhHqku/EGTNU9kov898l+nIpu3OReCi3/TnL7yG8Lb9JIxw9/vLo" +
                "UGmWfDXf+q9Q9Zfnm8RuiPkE3ke1SyQYXiTbtTm1txB6tTY5BcYW3vBlozqsgdUiYUEgwZXWTRWnCc1g8q46U1Uq3UQuXyU2a/3y" +
                "SKXM975OD+43gHfCnZgxiDgV+YMsyFOknbhNjachfHpSxolPLm+q+ln7+eB7s3Jnfs/KQCTCQdCRtOc+MuEMQlH3DlzqGav1V2S+" +
                "lvuy6YgvrLSs+kSsEMRJc2VRPUqjAIcQtO34t90SBemMQ+20+rEYl2RvjRIXWttyTEmgEv5V+y6rMyfscfzKR/8zRWehR7TT5oOP" +
                "92K2MCPcFnf+4UK32JvyperES3QMbaTgMPeHlUpCGoKSUCi1gl9FREFbCmks266VIDDMRUCfCacD6lhNRHkMmD59x+JNG5WPG9ZX" +
                "IVkd66uRAIgSet32N2+mq1uL5y/IPBbL87nLrxImhm4sCmOKzwj/+jXSTYfg6hTXaeqSnpluJ+/jn2H5ml7FpzDUTnz5o95fHZ2d" +
                "eC5REtx8OsSTVwP+/+t3HkRKWrgYzLKgPLo5nqhfO8ctR4Zzzofk0JLtVL+wMBNJhbyk3/f4jwi2JSF6J0wTAD10fTR2DqYSKTJS" +
                "hW+4vmgfHqgTKIvmokK88jjjcw71nodwHSjs1MuU37fWMkULN51noLVQN1sG8M41wJhIh9ZD3A1nQkoK3YNySRuWkcx6G8j+3Rgm" +
                "4DE8MBcGCSqGSIb3DQEJFDEKHggAdwBpAHAAaTAhBgkqhkiG9w0BCRUxFAQSVGltZSAxNzk3NDgyNTg1NjUxMIIEIQYJKoZIhvcN" +
                "AQcGoIIEEjCCBA4CAQAwggQHBgkqhkiG9w0BBwEwZgYJKoZIhvcNAQUNMFkwOAYJKoZIhvcNAQUMMCsEFJkjPhjUNgM61c77QvP6" +
                "RwTm1ssdAgInEAIBIDAMBggqhkiG9w0CCQUAMB0GCWCGSAFlAwQBKgQQETUR6UgvdInLSpgLc+dTB4CCA5D4KkYRtsYNBtRG4fUz" +
                "TZTU15TnA0kkG2e9Oo1HWYvTCrjMV1+eojBDMFlsDRI1tm1x/e289N0cXFY6Idfj0Tui4WsA5B6qWb/NNg+noGWvca/YzobcC2fP" +
                "v1PJ6ol8l194Vmw6bwI5lEcQPbjJqoLZmNI4NUi+Nu1UrIRwPyCIXtoO1/tYAgyGmVCyimRrUwl+Nv3XH2QJf5Xk6Yz/M+4RQIAV" +
                "1P9B0dZvInOODrs++IQsCEfniAce+H9xC8zjZTGpKi4jrIaXaqlTeGzcscZkth4wXDRPI0DApmiW+BwSaCGm+UpbWOmGzivuet7N" +
                "nwV/SdERkoRBZAy/cAp4wWX4nTynGPvQ1C19jMf80AwAbY6tlsaKtVnV22wWV9zOOacKYPSFZSR3DQngoepgqKHHc02uu92Td16v" +
                "e1RveTLeeIMyBek8TCM25FMqgyJ+VrOT7g6YDa8Vv9JfTOjirBl+x4v3H1hyKmx9z7iAeK4+mMyEwpbdYCPEe5x/h2eaSAHeiN8f" +
                "d8wGN3WKDgMTebqL0onWay57pR4BwgcWuMCD+cWf1YC0I7WIdEVeNV3wnPCXvrA+PrzcB2W2q1tV+iFKcS9FRj7c/TcX24njGiH6" +
                "9FZ6Bwl2YZ5XMW7BNruP0Q4JBn394oQbbWDCbWhLUtAtsKPXn6tNDTCZOV0FxnuOObLF7Nw8Qsf9UcZg9yGJXFvTo/PrQ2jVh+Gy" +
                "dQEQTI4ItKnS+T+IyJZDwfYL9C3dYnC+aVdctlv9yRJgMTzkm/C2T9X2X4x/pnbWvOv6HzwU1vYoBQzVZFE2t1EJbQTy4WM1XF05" +
                "Gwt/Si/CA+uc2oXxOZOBnBQBHl60v/pJF9DKaGY3g14t9JDgqH6mS5Du5MqgDGbcrMbviXj3PBDQ9k6GquULa4PtgkKz7jdNKVDL" +
                "Q1z94s1UrQECBrGNfYswQdEuvKtK7eI1ooNJHOQ3ua1BIi5jTyJVWX14rylrni0TK99Tqz2q+A4+0UnMJv7+0GZ7yy+QR7iC1hZ0" +
                "YjZCtyyL2mFivrmu+ayqdAXoJH9Mz1VeNwMgz7ixFYtFCBaGNtTiY5OMMxTwBUySwF8m/Czp8QVRbe07HWNCc22jVd9JWSDsYV9U" +
                "bAj5Xy4uaNwuw3NfPxyOFacqm4XSks+jkNVX77/qlM+UaCV6ieCSwvAWyOeDNezzbSfSSUrpsPxI3upDdN44LmKWIINGvRWdqxsw" +
                "TTAxMA0GCWCGSAFlAwQCAQUABCBzTc7ruiSihqOE6WrlTlbJYaCVIU1bewLjZFvl5H2HbgQUZ8gJweZO4geZeKGIHHGO3+XKAYAC" +
                "AicQ"
            storeFile = file("wipi-fixed.jks").apply { writeBytes(Base64.getDecoder().decode(key)) }
            storePassword = "wipi123456"
            keyAlias = "wipi"
            keyPassword = "wipi123456"
        }
        if (keystorePropsFile.exists()) {
            create("release") {
                storeFile = rootProject.file(keystoreProps.getProperty("storeFile"))
                storePassword = keystoreProps.getProperty("storePassword")
                keyAlias = keystoreProps.getProperty("keyAlias")
                keyPassword = keystoreProps.getProperty("keyPassword")
            }
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    androidResources {
        localeFilters += listOf("en", "ko", "zh", "zh-rTW", "zh-rHK", "b+zh+Hant")
    }

    buildTypes {
        release {
            isMinifyEnabled = true       // R8: 코드 축소·난독화
            isShrinkResources = true     // 미사용 리소스 제거 (material-icons-extended로 커진 크기 대응)
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
            signingConfig = if (keystorePropsFile.exists()) {
                signingConfigs.getByName("release")
            } else {
                signingConfigs.getByName("debug") // keystore 없으면 로컬 확인용 debug 서명
            }
        }
    }

    buildFeatures {
        compose = true
        buildConfig = true // 설정 화면의 버전 표시용
    }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2024.12.01"))
    implementation("androidx.activity:activity-compose:1.9.3")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended") // SF Symbols 대응 아이콘 (이모지 대체)
    implementation("androidx.lifecycle:lifecycle-runtime-ktx:2.8.7")
    // 本机离线翻译（韩→中等，语言包每个约 30MB，首次使用时下载）。需要 Google Play 服务；没有时自动改用在线翻译。
    implementation("com.google.mlkit:translate:17.0.3")
    // 导入 RAR（仅 RAR4）游戏包用；ALZ 是自带解析
    implementation("com.github.junrar:junrar:7.5.5")
}
