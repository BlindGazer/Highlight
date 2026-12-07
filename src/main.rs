#[cfg(windows)]
mod core;
#[cfg(windows)]
#[path = "platform/windows/mod.rs"]
mod windows;

#[cfg(windows)]
fn main() -> std::io::Result<()> {
    windows::run()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Эксперимент предназначен для Windows 11.");
}
