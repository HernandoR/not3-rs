#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `ssh` runs this executable as its SSH_ASKPASS helper to read a password the user typed.
    if let Some(secret) = not3code_lib::ssh_askpass_reply() {
        println!("{secret}");
        return;
    }
    not3code_lib::run()
}
