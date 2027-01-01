//! What is kept on disk in `~/.cache/wslides/`:
//!
//! - `pool/<slug>.jpg`: the pictures downloaded (the last [`POOL_MAX`]); a picture is set from
//!   here under its own name, so Plasma never sees the same path twice in a row.
//! - `history.bin`: FNV-1a 64 hashes (8 bytes each) of the pictures already shown, never shown twice.
//! - `state.json`: what the service does (current picture, next picture, errors), written by the
//!   service, read by the window.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::net::NetError;

pub const POOL_MAX: usize = 40;

pub fn dir() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache")
        });
    base.join(crate::APP_ID)
}

pub fn pool_dir() -> PathBuf {
    dir().join("pool")
}

/// A downloaded picture.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Pic {
    pub slug: String,
    pub title: String,
    pub path: PathBuf,
    pub resolution: String,
}

impl Pic {
    pub fn exists(&self) -> bool {
        self.path.is_file()
    }
}

/// Why the last attempt went wrong.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum Problem {
    Net(NetError),
    /// Every picture of the source was shown already.
    NoNew,
    /// No source: category or user name missing or wrong.
    BadSource,
    /// The desktop refused the picture (message of the tool).
    Desktop(String),
    Disk(String),
}

impl Problem {
    pub fn describe(&self) -> String {
        match self {
            Problem::Net(e) => e.describe(),
            Problem::NoNew => tr!("err.no_new"),
            Problem::BadSource => tr!("err.bad_source"),
            Problem::Desktop(m) => tr!("err.desktop", msg = m),
            Problem::Disk(m) => tr!("err.disk", msg = m),
        }
    }

    /// Worth a warning (the site's limit, no network) rather than an error.
    pub fn is_warning(&self) -> bool {
        matches!(
            self,
            Problem::Net(NetError::Limited(_) | NetError::Offline(_)) | Problem::NoNew
        )
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Busy {
    #[default]
    Idle,
    /// Downloading the next picture ahead.
    Prefetching,
    /// The user asked for the next picture and it is not there yet.
    Switching,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct State {
    pub current: Option<Pic>,
    /// Unix seconds the current picture was set.
    pub set_at: Option<u64>,
    /// The current picture came from the pool because nothing new could be downloaded.
    pub from_pool: bool,
    pub next: Option<Pic>,
    /// `Settings::source_key` the next picture and the page belong to.
    pub key: String,
    pub page: u32,
    pub busy: Busy,
    pub problem: Option<Problem>,
    /// Unix seconds of the next change on the timer (`None`: off).
    pub next_change: Option<u64>,
}

fn state_path() -> PathBuf {
    dir().join("state.json")
}

impl State {
    pub fn load() -> State {
        std::fs::read(state_path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(dir());
        if let Ok(s) = serde_json::to_vec_pretty(self) {
            let p = state_path();
            let tmp = p.with_extension("json.tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(&tmp, &p);
            }
        }
    }

    pub fn stamp() -> Option<std::time::SystemTime> {
        std::fs::metadata(state_path())
            .and_then(|m| m.modified())
            .ok()
    }
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// "14:30" in local time.
pub fn clock(secs: u64) -> String {
    let tt = secs as libc::time_t;
    // SAFETY: localtime_r only writes into `tm`.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&tt, &mut tm) }.is_null() {
        return String::new();
    }
    let today = {
        let now = now() as libc::time_t;
        let mut t2: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: as above.
        unsafe { libc::localtime_r(&now, &mut t2) };
        (t2.tm_year, t2.tm_yday) == (tm.tm_year, tm.tm_yday)
    };
    if today {
        format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
    } else {
        format!(
            "{:02}:{:02} {:02}/{:02}",
            tm.tm_hour,
            tm.tm_min,
            tm.tm_mday,
            tm.tm_mon + 1
        )
    }
}

/// The hashes of the pictures shown.
pub struct History {
    seen: HashSet<u64>,
}

fn history_path() -> PathBuf {
    dir().join("history.bin")
}

impl History {
    pub fn load() -> History {
        let b = std::fs::read(history_path()).unwrap_or_default();
        let seen = b
            .as_chunks::<8>()
            .0
            .iter()
            .map(|c| u64::from_le_bytes(*c))
            .collect();
        History { seen }
    }

    pub fn contains(&self, slug: &str) -> bool {
        self.seen.contains(&crate::feed::fnv1a(slug.as_bytes()))
    }

    pub fn record(&mut self, slug: &str) {
        use std::io::Write;
        let h = crate::feed::fnv1a(slug.as_bytes());
        if self.seen.insert(h) {
            let _ = std::fs::create_dir_all(dir());
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(history_path())
            {
                let _ = f.write_all(&h.to_le_bytes());
            }
        }
    }
}

/// Writes a picture into the pool (`pool/<slug>-<WxH>.jpg`).
pub fn store(slug: &str, resolution: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let d = pool_dir();
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let p = d.join(format!("{slug}-{resolution}.jpg"));
    let tmp = d.join(format!(".{slug}.part"));
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
    Ok(p)
}

/// The pictures of the pool, newest first.
pub fn pool() -> Vec<PathBuf> {
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(pool_dir())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("jpg")))
        .map(|p| {
            (
                std::fs::metadata(&p)
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH),
                p,
            )
        })
        .collect();
    v.sort_by_key(|a| std::cmp::Reverse(a.0));
    v.into_iter().map(|(_, p)| p).collect()
}

/// Keeps the newest [`POOL_MAX`] pictures, and always the ones in `keep`.
pub fn prune(keep: &[&Path]) {
    for p in pool().into_iter().skip(POOL_MAX) {
        if !keep.contains(&p.as_path()) {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// `pool/mountain_sunset_2-1920x1080.jpg` → slug and resolution.
pub fn pic_of(path: &Path) -> Pic {
    let stem = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let (slug, res) = match stem.rsplit_once('-') {
        Some((s, r)) if crate::feed::parse_resolution(r).is_some() => {
            (s.to_string(), r.to_string())
        }
        _ => (stem.clone(), String::new()),
    };
    Pic {
        title: crate::feed::pretty(&slug),
        slug,
        path: path.to_path_buf(),
        resolution: res,
    }
}
