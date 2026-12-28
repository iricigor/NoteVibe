//! Startup measurement (process creation → first painted frame) and a tiny log file.

use std::io::Write as _;
use std::path::Path;

use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::System::SystemInformation::{GetLocalTime, GetSystemTimePreciseAsFileTime};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

fn filetime_ticks(ft: FILETIME) -> u64 {
    (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
}

/// Milliseconds since Windows created this process (includes loader time before `main`).
pub fn ms_since_process_start() -> Option<f64> {
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let mut now = FILETIME::default();
    // SAFETY: GetCurrentProcess returns a pseudo-handle and every out-pointer is a valid local.
    let ok = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    };
    if ok == 0 {
        return None;
    }
    // SAFETY: `now` is a valid out-pointer.
    unsafe { GetSystemTimePreciseAsFileTime(&mut now) };
    let ticks = filetime_ticks(now).checked_sub(filetime_ticks(creation))?;
    Some(ticks as f64 / 10_000.0)
}

pub fn local_timestamp() -> String {
    let mut t = SYSTEMTIME::default();
    // SAFETY: `t` is a valid out-pointer.
    unsafe { GetLocalTime(&mut t) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

/// Startup milestones in milliseconds since process creation.
#[derive(Clone, Copy, Debug, Default)]
pub struct Milestones {
    pub main: Option<f64>,
    pub window_ready: Option<f64>,
    pub first_frame: Option<f64>,
}

impl Milestones {
    pub fn line(&self) -> String {
        let fmt = |value: Option<f64>| value.map_or_else(|| "?".to_owned(), |v| format!("{v:.1}"));
        format!(
            "{} | main {} ms | window+renderer {} ms | first frame {} ms",
            local_timestamp(),
            fmt(self.main),
            fmt(self.window_ready),
            fmt(self.first_frame)
        )
    }
}

pub fn append_line(path: &Path, line: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "{line}")
}

/// Append a diagnostic line to `%LOCALAPPDATA%\NoteVibe\notevibe.log`.
pub fn log(message: &str) {
    let line = format!("{} {message}", local_timestamp());
    let _ = append_line(&crate::doc::local_dir().join("notevibe.log"), &line);
}
