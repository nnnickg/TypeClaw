#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(any(windows, test))]
mod alt;
#[cfg(all(windows, test))]
mod batch;
#[cfg(any(windows, test))]
mod caps;
#[cfg(any(windows, test))]
mod diagnostics;
#[cfg(windows)]
mod editor;
#[cfg(windows)]
mod host;
#[cfg(windows)]
mod layouts;
#[cfg(any(windows, test))]
mod readback;
#[cfg(windows)]
mod selection;
#[cfg(windows)]
mod stages;
#[cfg(any(windows, test))]
mod timing;

#[cfg(windows)]
fn main() {
    if let Err(error) = host::run() {
        host::report(&error);
    }
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("TypeClaw for Windows requires Windows");
    std::process::ExitCode::FAILURE
}
