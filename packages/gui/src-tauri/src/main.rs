#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if let Some(code) = supercode_gui_lib::ssh_askpass::maybe_run() {
        std::process::exit(code);
    }
    supercode_gui_lib::run()
}
