//! Preparation ahead of the hover settling.
//!
//! One worker thread owns the cache, the WIC decoder and the PDF engine, and
//! keeps all three warm. The UI can ask for a file with a "prefetch" job while
//! the pointer is still moving; the work lands in the cache, so the preview
//! that follows is a read, not a decode.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Instant;

use crate::cache::Cache;
use crate::images;
use crate::pdf::PdfEngine;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Image,
    Video,
    Pdf,
    Other,
}

pub struct Job {
    pub gen: u64,
    pub path: PathBuf,
    pub kind: Kind,
    pub width: u32,
    pub page: usize,
    /// Prefetch jobs only fill the cache; they never paint.
    pub prefetch: bool,
}

pub struct Done {
    pub gen: u64,
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub pages: usize,
    pub page: usize,
    pub millis: u128,
    pub from_cache: bool,
}

pub struct Worker {
    tx: Sender<Job>,
    rx: Receiver<Done>,
}

impl Worker {
    pub fn new(cache_dir: PathBuf, pdfium: PathBuf) -> Worker {
        let (tx, jobrx) = channel::<Job>();
        let (donetx, rx) = channel::<Done>();
        std::thread::spawn(move || {
            let cache = Cache::new(cache_dir);
            let pdf = PdfEngine::new(&pdfium);
            while let Ok(job) = jobrx.recv() {
                let started = Instant::now();
                match job.kind {
                    Kind::Image => {
                        let tag = format!("img:{}", job.width);
                        if let Some((w, h, rgba)) = cache.get(&job.path, &tag) {
                            let _ = donetx.send(Done {
                                gen: job.gen,
                                path: job.path,
                                width: w,
                                height: h,
                                rgba,
                                pages: 0,
                                page: 0,
                                millis: started.elapsed().as_millis(),
                                from_cache: true,
                            });
                            continue;
                        }
                        if let Some((w, h, rgba)) = images::decode(&job.path, job.width) {
                            cache.put(&job.path, &tag, w, h, &rgba);
                            let _ = donetx.send(Done {
                                gen: job.gen,
                                path: job.path,
                                width: w,
                                height: h,
                                rgba,
                                pages: 0,
                                page: 0,
                                millis: started.elapsed().as_millis(),
                                from_cache: false,
                            });
                        }
                    }
                    Kind::Pdf => {
                        let tag = format!("pdf:{}:{}", job.width, job.page);
                        if let Some((w, h, rgba)) = cache.get(&job.path, &tag) {
                            let pages = pdf.as_ref().and_then(|p| p.page_count(&job.path)).unwrap_or(0);
                            let _ = donetx.send(Done {
                                gen: job.gen,
                                path: job.path,
                                width: w,
                                height: h,
                                rgba,
                                pages,
                                page: job.page,
                                millis: started.elapsed().as_millis(),
                                from_cache: true,
                            });
                            continue;
                        }
                        if let Some(engine) = pdf.as_ref() {
                            if let Some(page) = engine.render(&job.path, job.page, job.width) {
                                cache.put(&job.path, &tag, page.width, page.height, &page.rgba);
                                let _ = donetx.send(Done {
                                    gen: job.gen,
                                    path: job.path,
                                    width: page.width,
                                    height: page.height,
                                    rgba: page.rgba,
                                    pages: page.page_count,
                                    page: page.page_index,
                                    millis: started.elapsed().as_millis(),
                                    from_cache: false,
                                });
                            }
                        }
                    }
                    _ => {}
                }
            }
        });
        Worker { tx, rx }
    }

    pub fn submit(&self, job: Job) {
        let _ = self.tx.send(job);
    }

    pub fn poll(&self) -> Option<Done> {
        let mut last = None;
        while let Ok(d) = self.rx.try_recv() {
            last = Some(d);
        }
        last
    }
}
