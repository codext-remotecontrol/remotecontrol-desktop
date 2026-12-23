//! Engine logs: the Xcode console on iOS, logcat on Android.

use std::sync::Once;

pub fn init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let filter = tracing_subscriber::EnvFilter::try_from_env("RC_LOG")
            .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn,rc_engine=info"));
        let sub = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_ansi(false);
        #[cfg(target_os = "android")]
        let _ = sub.without_time().with_writer(|| Logcat).try_init();
        #[cfg(not(target_os = "android"))]
        let _ = sub.with_writer(std::io::stderr).try_init();
    });
}

#[cfg(target_os = "android")]
struct Logcat;

#[cfg(target_os = "android")]
impl std::io::Write for Logcat {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        use std::ffi::{CString, c_char, c_int};
        #[link(name = "log")]
        unsafe extern "C" {
            fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
        }
        const INFO: c_int = 4;
        let line: Vec<u8> = buf.iter().copied().filter(|b| *b != 0).collect();
        if let Ok(line) = CString::new(line) {
            unsafe { __android_log_write(INFO, c"RemoteControl".as_ptr(), line.as_ptr()) };
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
