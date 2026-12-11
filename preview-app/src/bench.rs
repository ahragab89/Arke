//! Benchmark harness: `hoverpeek.exe --bench <folder>`.
//!
//! Measures the numbers the design is judged on, on this machine, with the
//! files in the folder: video time to first frame (Media Foundation, and libmpv
//! for comparison), PDF first page and page-to-page, image decode, switching
//! between two files, and the process working set. Writes bench-report.md next
//! to the exe and prints the same table.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HINSTANCE, HWND};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::pdf::PdfEngine;
use crate::video::mf::MfPlayer;
use crate::video::mpv::Mpv;
use crate::{images, win};

fn peak_working_set_mb() -> f64 {
    unsafe {
        let mut counters = PROCESS_MEMORY_COUNTERS::default();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb).is_ok() {
            counters.PeakWorkingSetSize as f64 / (1024.0 * 1024.0)
        } else {
            0.0
        }
    }
}

fn working_set_mb() -> f64 {
    unsafe {
        let mut counters = PROCESS_MEMORY_COUNTERS::default();
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb).is_ok() {
            counters.WorkingSetSize as f64 / (1024.0 * 1024.0)
        } else {
            0.0
        }
    }
}

fn find(folder: &Path, exts: &[&str]) -> Option<PathBuf> {
    let mut best: Option<PathBuf> = None;
    let mut best_size = 0u64;
    if let Ok(rd) = std::fs::read_dir(folder) {
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if exts.contains(&ext.as_str()) {
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                if size > best_size {
                    best_size = size;
                    best = Some(p);
                }
            }
        }
    }
    best
}

fn hidden_window() -> HWND {
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            windows::core::w!("STATIC"),
            windows::core::w!("hoverpeek-bench"),
            WS_POPUP,
            0,
            0,
            64,
            64,
            HWND::default(),
            HMENU(std::ptr::null_mut()),
            HINSTANCE(std::ptr::null_mut()),
            None,
        )
        .unwrap_or_default()
    }
}

pub fn run(folder: &Path) {
    let mut lines: Vec<String> = Vec::new();
    lines.push(format!("# HoverPeek benchmark - {}", folder.display()));
    lines.push(String::new());
    lines.push(format!(
        "Working set before measuring: {:.1} MB",
        working_set_mb()
    ));
    lines.push(String::new());
    lines.push("| what | engine | ms |".into());
    lines.push("|---|---|---|".into());

    // --- video: Media Foundation, time to first frame
    if let Some(video) = find(folder, &["mp4", "mkv", "mov", "avi", "webm", "wmv"]) {
        if let Some(player) = MfPlayer::new() {
            let t = Instant::now();
            player.load(&video);
            let mut first = None;
            let deadline = Instant::now() + Duration::from_secs(8);
            while Instant::now() < deadline {
                if player.newest().is_some() {
                    first = Some(t.elapsed().as_millis());
                    break;
                }
                win::pump();
                std::thread::sleep(Duration::from_millis(5));
            }
            match first {
                Some(ms) => lines.push(format!("| video first frame ({}) | Media Foundation | {} |", name(&video), ms)),
                None => lines.push(format!("| video first frame ({}) | Media Foundation | FAILED |", name(&video))),
            }
            // seek latency: ask for 5s and time the next frame
            let t = Instant::now();
            player.seek(5.0);
            let mut seek = None;
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if player.newest().is_some() {
                    seek = Some(t.elapsed().as_millis());
                    break;
                }
                win::pump();
                std::thread::sleep(Duration::from_millis(5));
            }
            if let Some(ms) = seek {
                lines.push(format!("| video seek to 5s | Media Foundation | {} |", ms));
            }
            player.stop();
        }

        // --- video: libmpv, for comparison
        let dll = win::exe_dir().join("libmpv-2.dll");
        let hwnd = hidden_window();
        if let Some(mpv) = Mpv::new(&dll, hwnd) {
            let t = Instant::now();
            mpv.load(&video);
            let mut first = None;
            let deadline = Instant::now() + Duration::from_secs(8);
            while Instant::now() < deadline {
                if mpv.video_size().is_some() {
                    first = Some(t.elapsed().as_millis());
                    break;
                }
                win::pump();
                std::thread::sleep(Duration::from_millis(5));
            }
            match first {
                Some(ms) => lines.push(format!("| video first frame ({}) | libmpv | {} |", name(&video), ms)),
                None => lines.push(format!("| video first frame ({}) | libmpv | FAILED |", name(&video))),
            }
            mpv.stop();
        }
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }

    // --- PDF: first page and page-to-page
    let pdfium = win::exe_dir().join("pdfium.dll");
    if let (Some(pdf), Some(engine)) = (find(folder, &["pdf"]), PdfEngine::new(&pdfium)) {
        let t = Instant::now();
        let first = engine.render(&pdf, 0, 900);
        match first {
            Some(page) => {
                lines.push(format!(
                    "| pdf first page ({}, {} pages) | PDFium | {} |",
                    name(&pdf),
                    page.page_count,
                    t.elapsed().as_millis()
                ));
                let t = Instant::now();
                if engine.render(&pdf, 1, 900).is_some() {
                    lines.push(format!("| pdf page 1 -> 2 | PDFium | {} |", t.elapsed().as_millis()));
                }
            }
            None => lines.push(format!("| pdf first page ({}) | PDFium | FAILED |", name(&pdf))),
        }
    }

    // --- images
    if let Some(image) = find(folder, &["jpg", "jpeg", "png", "bmp", "tif", "tiff", "webp"]) {
        let t = Instant::now();
        let ok = images::decode(&image, 900).is_some();
        lines.push(format!(
            "| image decode to 900px ({}) | WIC | {} |",
            name(&image),
            if ok { t.elapsed().as_millis().to_string() } else { "FAILED".into() }
        ));
    }

    lines.push(String::new());
    lines.push(format!("Working set after measuring: {:.1} MB", working_set_mb()));
    lines.push(format!(
        "Peak working set during the run (video decode, PDF render): {:.1} MB",
        peak_working_set_mb()
    ));

    let text = lines.join("\n");
    println!("{text}");
    let out = win::exe_dir().join("bench-report.md");
    let _ = std::fs::write(&out, &text);
    println!("\nwritten to {}", out.display());
}

fn name(p: &Path) -> String {
    p.file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default()
}
