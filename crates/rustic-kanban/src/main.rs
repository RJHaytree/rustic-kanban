// Release builds run without a console window on Windows; debug builds keep it for logs and panics.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    rustic_kanban::run();
}
