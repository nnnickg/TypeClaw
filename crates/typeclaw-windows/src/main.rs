#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(any(windows, test))]
mod alt;
#[cfg(any(windows, test))]
mod correction;
#[cfg(windows)]
mod editor;
#[cfg(windows)]
mod host;
#[cfg(windows)]
mod layouts;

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
