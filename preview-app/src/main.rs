#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod bench;
mod cache;
mod hook;
mod images;
mod pdf;
mod prefetch;
mod shell;
mod video;
mod win;

use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};

fn main() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    win::init_logging();

    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--bench") {
        let folder = args.get(i + 1).cloned().unwrap_or_else(|| ".".to_string());
        bench::run(std::path::Path::new(&folder));
        return;
    }

    if let Err(e) = app::run() {
        win::log(&format!("fatal: {e}"));
    }
}
