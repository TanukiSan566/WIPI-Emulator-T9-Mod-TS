# WipiNative의 external 함수는 JNI(Java_com_parkjeongseop_wipi_WipiNative_*)로 호출되므로 R8이 제거/난독화하면 안 됨
-keep class com.parkjeongseop.wipi.WipiNative { *; }
-keepclasseswithmembernames class * {
    native <methods>;
}
# Rust 翻译线程通过 JNI 按名字调用 MlKitBridge.translate，不能被 R8 移除/改名
-keep class com.parkjeongseop.wipi.MlKitBridge { *; }
-keep class com.parkjeongseop.wipi.LocalMtBridge { *; }
-keep class com.parkjeongseop.wipi.LocalMtNative { *; }
