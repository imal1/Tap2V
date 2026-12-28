#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
#[cfg(not(target_os = "android"))]
include!("launch.rs");
#[cfg(not(target_os = "android"))]
fn main() {
    if let Err(e) = run() {
        eprintln!("Tap2V: {e:#}");
        std::process::exit(1);
    }
}

#[cfg(target_os = "android")]
fn main() {}
