use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use egui;

use crate::decoder::{
    DecodedImage, ThumbnailRgba, decode_fast_preview, decode_full_image, decode_thumbnail,
};
use crate::formats::scan_folder_images;

const MAX_CACHE_BYTES: usize = 512 * 1024 * 1024;
const MIN_CACHE_ITEMS: usize = 4;
const THUMB_MAX_SIDE: u32 = 128;

pub enum FullImageState {
    Loading,
    Ready(Arc<DecodedImage>),
    Error(String),
}

pub enum ThumbState {
    Pending,
    Ready(ThumbnailRgba),
    Failed,
}

pub struct FolderScanResult {
    pub folder: PathBuf,
    pub target_file: Option<PathBuf>,
    pub files: Vec<PathBuf>,
}

struct FullQueue {
    priority: VecDeque<PathBuf>,
    prefetch: VecDeque<PathBuf>,
    in_flight: HashSet<PathBuf>,
    shutdown: bool,
}

struct ThumbQueue {
    items: VecDeque<PathBuf>,
    in_flight: HashSet<PathBuf>,
    shutdown: bool,
}

struct CacheEntry {
    image: Arc<DecodedImage>,
    last_used: u64,
}

pub struct MediaEngine {
    ctx: egui::Context,
    full_queue: Arc<(Mutex<FullQueue>, Condvar)>,
    thumb_queue: Arc<(Mutex<ThumbQueue>, Condvar)>,
    full_cache: Arc<Mutex<HashMap<PathBuf, CacheEntry>>>,
    full_errors: Arc<Mutex<HashMap<PathBuf, String>>>,
    thumb_cache: Arc<Mutex<HashMap<PathBuf, ThumbState>>>,
    pending_folder_scan: Arc<Mutex<Option<FolderScanResult>>>,
    access_tick: Mutex<u64>,
}

impl MediaEngine {
    pub fn new(ctx: egui::Context, max_texture_side: u32) -> Self {
        let full_queue = Arc::new((
            Mutex::new(FullQueue {
                priority: VecDeque::new(),
                prefetch: VecDeque::new(),
                in_flight: HashSet::new(),
                shutdown: false,
            }),
            Condvar::new(),
        ));

        let thumb_queue = Arc::new((
            Mutex::new(ThumbQueue {
                items: VecDeque::new(),
                in_flight: HashSet::new(),
                shutdown: false,
            }),
            Condvar::new(),
        ));

        let full_cache: Arc<Mutex<HashMap<PathBuf, CacheEntry>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let full_errors: Arc<Mutex<HashMap<PathBuf, String>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let thumb_cache: Arc<Mutex<HashMap<PathBuf, ThumbState>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let pending_folder_scan: Arc<Mutex<Option<FolderScanResult>>> =
            Arc::new(Mutex::new(None));
        let priority_busy = Arc::new(AtomicBool::new(false));

        // Spawn 2 full-image decode workers (priority-first with 2-stage preview)
        for idx in 0..2 {
            let fq = Arc::clone(&full_queue);
            let fc = Arc::clone(&full_cache);
            let fe = Arc::clone(&full_errors);
            let pb = Arc::clone(&priority_busy);
            let ctx_clone = ctx.clone();
            thread::Builder::new()
                .name(format!("picasso-full-{idx}"))
                .spawn(move || {
                    loop {
                        let (path, is_priority) = {
                            let (lock, cv) = &*fq;
                            let mut q = lock.lock().unwrap();
                            loop {
                                if q.shutdown {
                                    return;
                                }
                                if let Some(p) = q.priority.pop_front() {
                                    break (p, true);
                                }
                                if let Some(p) = q.prefetch.pop_front() {
                                    break (p, false);
                                }
                                q = cv.wait(q).unwrap();
                            }
                        };

                        if is_priority {
                            pb.store(true, Ordering::Release);
                            // Stage 1: Instant screen-sized preview if large/heavy
                            if let Some(preview) = decode_fast_preview(&path) {
                                let still_needs_full = preview.is_preview;
                                insert_cache_entry(&fc, &path, Arc::new(preview));
                                fe.lock().unwrap().remove(&path);
                                ctx_clone.request_repaint();

                                if !still_needs_full {
                                    pb.store(false, Ordering::Release);
                                    let (lock, _) = &*fq;
                                    lock.lock().unwrap().in_flight.remove(&path);
                                    continue;
                                }
                            }
                        }

                        // Stage 2 (or direct full decode for fast files)
                        match decode_full_image(&path, max_texture_side) {
                            Ok(img) => {
                                insert_cache_entry(&fc, &path, Arc::new(img));
                                fe.lock().unwrap().remove(&path);
                            }
                            Err(err) => {
                                // Keep preview if Stage 1 succeeded, otherwise record error
                                let has_preview = fc.lock().unwrap().contains_key(&path);
                                if !has_preview {
                                    fe.lock().unwrap().insert(path.clone(), err);
                                }
                            }
                        }

                        if is_priority {
                            pb.store(false, Ordering::Release);
                        }
                        {
                            let (lock, _) = &*fq;
                            lock.lock().unwrap().in_flight.remove(&path);
                        }
                        ctx_clone.request_repaint();
                    }
                })
                .ok();
        }

        // Spawn 2 thumbnail workers (yielding briefly while active priority image decodes)
        for idx in 0..2 {
            let tq = Arc::clone(&thumb_queue);
            let tc = Arc::clone(&thumb_cache);
            let pb = Arc::clone(&priority_busy);
            let ctx_clone = ctx.clone();
            thread::Builder::new()
                .name(format!("picasso-thumb-{idx}"))
                .spawn(move || {
                    loop {
                        while pb.load(Ordering::Acquire) {
                            thread::sleep(Duration::from_millis(12));
                        }

                        let path = {
                            let (lock, cv) = &*tq;
                            let mut q = lock.lock().unwrap();
                            loop {
                                if q.shutdown {
                                    return;
                                }
                                if let Some(p) = q.items.pop_front() {
                                    break p;
                                }
                                q = cv.wait(q).unwrap();
                            }
                        };

                        let state = match decode_thumbnail(&path, THUMB_MAX_SIDE) {
                            Ok(thumb) => ThumbState::Ready(thumb),
                            Err(_) => ThumbState::Failed,
                        };

                        tc.lock().unwrap().insert(path.clone(), state);
                        {
                            let (lock, _) = &*tq;
                            lock.lock().unwrap().in_flight.remove(&path);
                        }
                        ctx_clone.request_repaint();
                    }
                })
                .ok();
        }

        Self {
            ctx,
            full_queue,
            thumb_queue,
            full_cache,
            full_errors,
            thumb_cache,
            pending_folder_scan,
            access_tick: Mutex::new(1),
        }
    }

    pub fn scan_folder_async(&self, folder: PathBuf, target_file: Option<PathBuf>) {
        let out = Arc::clone(&self.pending_folder_scan);
        let ctx_clone = self.ctx.clone();
        thread::Builder::new()
            .name("picasso-scan".to_string())
            .spawn(move || {
                let files = scan_folder_images(&folder);
                *out.lock().unwrap() = Some(FolderScanResult {
                    folder,
                    target_file,
                    files,
                });
                ctx_clone.request_repaint();
            })
            .ok();
    }

    pub fn take_folder_scan(&self) -> Option<FolderScanResult> {
        self.pending_folder_scan.lock().unwrap().take()
    }

    pub fn get_or_request_full(&self, path: &Path) -> FullImageState {
        {
            let mut cache = self.full_cache.lock().unwrap();
            if let Some(entry) = cache.get_mut(path) {
                let mut tick = self.access_tick.lock().unwrap();
                *tick += 1;
                entry.last_used = *tick;
                return FullImageState::Ready(Arc::clone(&entry.image));
            }
        }

        if let Some(err) = self.full_errors.lock().unwrap().get(path) {
            return FullImageState::Error(err.clone());
        }

        self.enqueue_full(path, true);
        FullImageState::Loading
    }

    pub fn prefetch(&self, paths: &[PathBuf]) {
        for p in paths {
            let already = {
                let cache = self.full_cache.lock().unwrap();
                cache.contains_key(p)
            };
            if already || self.full_errors.lock().unwrap().contains_key(p) {
                continue;
            }
            self.enqueue_full(p, false);
        }
    }

    pub fn invalidate_full(&self, path: &Path) {
        self.full_cache.lock().unwrap().remove(path);
        self.full_errors.lock().unwrap().remove(path);
    }

    pub fn clear_thumbs(&self) {
        self.thumb_cache.lock().unwrap().clear();
        let (lock, _) = &*self.thumb_queue;
        let mut q = lock.lock().unwrap();
        q.items.clear();
    }

    pub fn take_ready_thumbnail(&self, path: &Path) -> Option<Result<ThumbnailRgba, ()>> {
        let mut tc = self.thumb_cache.lock().unwrap();
        match tc.get(path) {
            Some(ThumbState::Ready(_)) => {
                if let Some(ThumbState::Ready(t)) = tc.remove(path) {
                    return Some(Ok(t));
                }
                None
            }
            Some(ThumbState::Failed) => Some(Err(())),
            Some(ThumbState::Pending) => None,
            None => {
                tc.insert(path.to_path_buf(), ThumbState::Pending);
                drop(tc);
                let (lock, cv) = &*self.thumb_queue;
                let mut q = lock.lock().unwrap();
                if q.in_flight.insert(path.to_path_buf()) {
                    q.items.push_back(path.to_path_buf());
                    cv.notify_one();
                }
                None
            }
        }
    }

    pub fn prioritize_thumbnail(&self, path: &Path) {
        let tc = self.thumb_cache.lock().unwrap();
        if matches!(
            tc.get(path),
            Some(ThumbState::Ready(_)) | Some(ThumbState::Failed)
        ) {
            return;
        }
        let needs_insert = !tc.contains_key(path);
        drop(tc);

        if needs_insert {
            self.thumb_cache
                .lock()
                .unwrap()
                .insert(path.to_path_buf(), ThumbState::Pending);
        }

        let (lock, cv) = &*self.thumb_queue;
        let mut q = lock.lock().unwrap();
        if q.in_flight.insert(path.to_path_buf()) {
            q.items.push_front(path.to_path_buf());
            cv.notify_one();
        }
    }

    fn enqueue_full(&self, path: &Path, priority: bool) {
        let (lock, cv) = &*self.full_queue;
        let mut q = lock.lock().unwrap();
        if q.in_flight.insert(path.to_path_buf()) {
            if priority {
                q.priority.push_front(path.to_path_buf());
            } else {
                q.prefetch.push_back(path.to_path_buf());
            }
            cv.notify_one();
        } else if priority
            && let Some(pos) = q.prefetch.iter().position(|p| p == path)
            && let Some(p) = q.prefetch.remove(pos)
        {
            q.priority.push_front(p);
            cv.notify_one();
        }
    }
}

impl Drop for MediaEngine {
    fn drop(&mut self) {
        {
            let (lock, cv) = &*self.full_queue;
            lock.lock().unwrap().shutdown = true;
            cv.notify_all();
        }
        {
            let (lock, cv) = &*self.thumb_queue;
            lock.lock().unwrap().shutdown = true;
            cv.notify_all();
        }
    }
}

fn insert_cache_entry(
    fc: &Arc<Mutex<HashMap<PathBuf, CacheEntry>>>,
    path: &Path,
    image: Arc<DecodedImage>,
) {
    let mut cache = fc.lock().unwrap();
    let next_tick = cache.values().map(|e| e.last_used).max().unwrap_or(0) + 1;
    cache.insert(
        path.to_path_buf(),
        CacheEntry {
            image,
            last_used: next_tick,
        },
    );
    evict_lru(&mut cache);
}

fn evict_lru(cache: &mut HashMap<PathBuf, CacheEntry>) {
    let mut total_bytes: usize = cache.values().map(|e| e.image.byte_size()).sum();
    while cache.len() > MIN_CACHE_ITEMS && total_bytes > MAX_CACHE_BYTES {
        let oldest = cache
            .iter()
            .min_by_key(|(_, e)| e.last_used)
            .map(|(k, _)| k.clone());
        let Some(key) = oldest else {
            break;
        };
        if let Some(removed) = cache.remove(&key) {
            total_bytes = total_bytes.saturating_sub(removed.image.byte_size());
        }
    }
}
