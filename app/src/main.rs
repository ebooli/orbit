#![windows_subsystem = "windows"]

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = orbit::app::run(&args) {
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
        let text = windows::core::HSTRING::from(format!("Orbit could not start.\n\n{e}"));
        unsafe { MessageBoxW(None, &text, windows::core::w!("Orbit"), MB_ICONERROR) };
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Orbit runs on Windows only.");
}
