//! Forge on a computer. The program stays beside the clock and does the work, so paired devices can reach it. Its window
//! is a second, separate run of the same program that only draws and asks: closed, it costs nothing.

// No console window next to the app on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod background;
mod choose;
mod command;
mod ui;

fn main() {
    let has = |flag: &str| std::env::args().any(|a| a == flag);
    let end = if has("--window") { ui::run() } else { background::run(has("--hidden")) };
    if let Err(error) = end {
        eprintln!("forge: {error}");
        background::say_problem(&error);
        std::process::exit(1);
    }
}
