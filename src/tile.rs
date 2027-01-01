//! The live tile on the dock's Start screen (`w11ui::tile`, rules:
//! `w11ui/docs/design/6-tiles.md`): the wallpaper on the desktop with its name, then the next
//! one (peek: the picture, then its name and when it comes). The dock gets small copies
//! (`~/.cache/wslides/tile/`), not the 4K wallpapers. The service writes the tile whenever the
//! pictures or the timer change; `wslides --tile` (run by the dock once a day, `X-W11-Tile`)
//! writes it from `state.json` when the service does not run.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};

use w11ui::tile::{Frame, Template, Tile};

use crate::store::{Pic, State};

pub const DESKTOP_ID: &str = "wslides";
/// Longest side of a copy: a large tile is 216 px, wide tiles crop a 16:9 picture little; twice
/// that on a HiDPI screen.
const SIDE: u32 = 640;

fn dir() -> PathBuf {
    crate::store::dir().join("tile")
}

/// The copy's name changes with the picture (path, time, size): the dock's texture cache, keyed
/// by the file's path, never shows an old picture.
fn copy_name(p: &Path) -> Option<String> {
    let m = std::fs::metadata(p).ok()?;
    let mut h = DefaultHasher::new();
    p.hash(&mut h);
    m.modified().ok()?.hash(&mut h);
    m.len().hash(&mut h);
    Some(format!("{:016x}.jpg", h.finish()))
}

fn make_copy(src: &Path, dst: &Path) -> Result<(), String> {
    let img = image::ImageReader::open(src)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| e.to_string())?;
    let small = img.thumbnail(SIDE, SIDE).into_rgb8();
    let tmp = dst.with_extension("tmp");
    let f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    let mut enc =
        image::codecs::jpeg::JpegEncoder::new_with_quality(std::io::BufWriter::new(f), 85);
    enc.encode_image(&small).map_err(|e| e.to_string())?;
    drop(enc);
    std::fs::rename(&tmp, dst).map_err(|e| e.to_string())
}

/// The copy of a picture, made if missing; its name goes into `keep`.
fn copy_of(p: &Pic, keep: &mut Vec<String>) -> Option<PathBuf> {
    if !p.exists() {
        return None;
    }
    let name = copy_name(&p.path)?;
    let copy = dir().join(&name);
    if !copy.is_file() && make_copy(&p.path, &copy).is_err() {
        return None;
    }
    keep.push(name);
    Some(copy)
}

/// What the tile shows; the same key is not written twice.
#[derive(Clone, PartialEq)]
pub struct Shown {
    current: Option<Pic>,
    next: Option<Pic>,
    next_change: Option<u64>,
}

impl Shown {
    pub fn of(s: &State) -> Shown {
        Shown {
            current: s.current.clone(),
            next: s.next.clone(),
            next_change: s.next_change,
        }
    }
}

/// Writes the tile (or clears it when no wallpaper was set yet).
pub fn publish(s: &Shown) {
    let _ = std::fs::create_dir_all(dir());
    let mut keep = vec![];
    let mut frames = vec![];
    if let Some(cur) = &s.current
        && let Some(img) = copy_of(cur, &mut keep)
    {
        frames.push(Frame {
            template: Template::Image,
            title: cur.title.clone(),
            image: Some(img),
            ..Default::default()
        });
        if let Some(next) = &s.next
            && let Some(img) = copy_of(next, &mut keep)
        {
            let when = match s.next_change {
                Some(t) => tr!("status.next_at", time = crate::store::clock(t)),
                None => tr!("status.manual"),
            };
            frames.push(Frame {
                template: Template::Peek,
                title: tr!("pic.next"),
                lines: vec![next.title.clone(), when],
                image: Some(img),
                ..Default::default()
            });
        }
    }
    // copies no frame uses any more
    if let Ok(rd) = std::fs::read_dir(dir()) {
        for e in rd.flatten() {
            if !keep.contains(&e.file_name().to_string_lossy().into_owned()) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let r = if frames.is_empty() {
        w11ui::tile::clear(DESKTOP_ID)
    } else {
        let tile = Tile {
            frames,
            // the time of the next change goes stale: the service rewrites the tile on every
            // change, `--tile` once a day; a week-old tile is wrong, the plain icon is not
            expires: Some(w11ui::tile::now() + 7 * 86400),
            ..Default::default()
        };
        w11ui::tile::publish(DESKTOP_ID, &tile)
    };
    if let Err(e) = r {
        eprintln!("wslides: tile: {e}");
    }
}

/// The service's tile writer: a worker thread that writes the newest state it was sent (decoding
/// a 4K picture takes a moment; the service's loop does not wait for it).
pub struct Writer {
    tx: Sender<Shown>,
    last: Option<Shown>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Writer {
    pub fn start() -> Writer {
        let (tx, rx) = channel::<Shown>();
        let thread = std::thread::Builder::new()
            .name("tile".into())
            .spawn(move || {
                while let Ok(mut s) = rx.recv() {
                    // only the newest of what came meanwhile
                    while let Ok(n) = rx.try_recv() {
                        s = n;
                    }
                    publish(&s);
                }
            })
            .ok();
        Writer {
            tx,
            last: None,
            thread,
        }
    }

    pub fn update(&mut self, s: &State) {
        let shown = Shown::of(s);
        if self.last.as_ref() != Some(&shown) {
            let _ = self.tx.send(shown.clone());
            self.last = Some(shown);
        }
    }

    /// Writes the last state and waits for it (the service quits).
    pub fn finish(mut self, s: &State) {
        self.update(s);
        drop(self.tx);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// `wslides --tile`: write the tile from `state.json`, exit. A running service keeps the tile
/// up to date itself.
pub fn run() -> i32 {
    if crate::daemon::running() {
        return 0;
    }
    let s = crate::settings::Settings::load();
    crate::settings::init_language(&s);
    let mut st = State::load();
    // no service: no timer
    st.next_change = None;
    publish(&Shown::of(&st));
    0
}
