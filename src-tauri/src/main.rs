#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    peekbit_daemon_lib::run();
}
