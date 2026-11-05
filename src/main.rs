//! SatMasker desktop app. (The command-line tool is `satmasker-cli`.)
#![cfg_attr(windows, windows_subsystem = "windows")]

mod gui;

/// Taskbar identity; must match the AppUserModelID of the installer's
/// shortcuts (packaging/SatMasker.iss) so a pinned shortcut and the running
/// window share one taskbar button.
#[cfg(windows)]
fn set_app_user_model_id() {
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SetCurrentProcessExplicitAppUserModelID(app_id: *const u16) -> i32;
    }
    let id: Vec<u16> = "WestwoodAstro.SatMasker".encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `id` is a NUL-terminated UTF-16 string that outlives the call.
    unsafe {
        SetCurrentProcessExplicitAppUserModelID(id.as_ptr());
    }
}

fn main() {
    #[cfg(windows)]
    set_app_user_model_id();
    if let Err(e) = gui::run() {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("SatMasker")
            .set_description(format!("SatMasker could not start:\n\n{e}"))
            .show();
    }
}
