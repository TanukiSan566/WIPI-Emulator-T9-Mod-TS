//! Android host for the wie emulator core — JNI bridge over wipi_core.

pub mod log_throttle;
pub mod memdiag;

#[cfg(target_os = "android")]
mod jni_bridge;
