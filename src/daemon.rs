//! The background service (`wslides --daemon`): the timer, the downloads, the tray icon.
//! It takes commands on a Unix socket (`$XDG_RUNTIME_DIR/wslides/daemon.socket`, one word per
//! connection: `next`, `reload`, `quit`, `ping`) and writes what it does to `state.json`.
//!
//! The next picture is always downloaded ahead, so "next" sets it at once.

use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use crate::feed;
use crate::settings::Settings;
use crate::store::{self, Busy, History, Pic, Problem, State};
use crate::tray::{self, Tray};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    Next,
    Reload,
    Quit,
    ToggleAuto,
    OpenWindow,
    OpenFolder,
    OpenPage,
    Ping,
}

impl Cmd {
    fn word(self) -> &'static str {
        match self {
            Cmd::Next => "next",
            Cmd::Reload => "reload",
            Cmd::Quit => "quit",
            Cmd::ToggleAuto => "toggle-auto",
            Cmd::OpenWindow => "open",
            Cmd::OpenFolder => "folder",
            Cmd::OpenPage => "page",
            Cmd::Ping => "ping",
        }
    }

    fn parse(w: &str) -> Option<Cmd> {
        [
            Cmd::Next,
            Cmd::Reload,
            Cmd::Quit,
            Cmd::ToggleAuto,
            Cmd::OpenWindow,
            Cmd::OpenFolder,
            Cmd::OpenPage,
            Cmd::Ping,
        ]
        .into_iter()
        .find(|c| c.word() == w.trim())
    }
}

pub enum Msg {
    Cmd(Cmd),
    /// A download ended: the picture, or why not; the source key it was for.
    Fetched(Result<Pic, Problem>, String, u32),
}

fn socket() -> PathBuf {
    w11ui::instance::dir(crate::APP_ID).join("daemon.socket")
}

/// Sends a command to the running service. `false` if none runs.
pub fn send(cmd: Cmd) -> bool {
    let Ok(mut s) = UnixStream::connect(socket()) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(3)));
    if s.write_all(cmd.word().as_bytes()).is_err() || s.shutdown(std::net::Shutdown::Write).is_err()
    {
        return false;
    }
    let mut reply = String::new();
    s.read_to_string(&mut reply).is_ok() && reply.trim() == "ok"
}

pub fn running() -> bool {
    send(Cmd::Ping)
}

/// Starts the service in its own process group (it outlives the window).
pub fn spawn() -> bool {
    use std::os::unix::process::CommandExt;
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    std::process::Command::new(exe)
        .arg("--daemon")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .is_ok()
}

/// Starts the service if it does not run, and waits until it answers (at most 3 s).
pub fn ensure() -> bool {
    if running() {
        return true;
    }
    if !spawn() {
        return false;
    }
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(100));
        if running() {
            return true;
        }
    }
    false
}

/// Downloads the next unseen picture of the source. Moves to the next feed page when every
/// picture of a page was shown; tries the public feed when the paged one is empty.
pub fn fetch(s: &Settings, page: &mut u32) -> Result<Pic, Problem> {
    let src = s.source();
    let res = s.resolution();
    let mut history = History::load();
    let mut used_public = false;
    let mut last: Option<Problem> = None;
    for _ in 0..4 {
        let url = feed::feed_url(&src, &res, *page).map_err(|_| Problem::BadSource)?;
        let mut xml = crate::net::feed(&url, &s.dsid).map_err(Problem::Net)?;
        if feed::links(&xml).is_empty()
            && !used_public
            && let Some(p) = feed::public_feed_url(&src)
        {
            used_public = true;
            xml = crate::net::feed(&p, &s.dsid).map_err(Problem::Net)?;
        }
        let titles = feed::titles(&xml);
        let links = feed::links(&xml);
        let mut seen = 0;
        for link in &links {
            let Some(slug) = feed::slug(link) else {
                continue;
            };
            if history.contains(slug) {
                seen += 1;
                continue;
            }
            let Some(dl) = feed::download_url(slug, &res) else {
                continue;
            };
            match crate::net::jpeg(&dl, &s.dsid) {
                Ok(bytes) => {
                    let path = store::store(slug, &res, &bytes).map_err(Problem::Disk)?;
                    history.record(slug);
                    let title = titles
                        .iter()
                        .find(|(l, _)| l == link)
                        .map(|(_, t)| t.to_string())
                        .unwrap_or_else(|| feed::pretty(slug));
                    return Ok(Pic {
                        slug: slug.to_string(),
                        title,
                        path,
                        resolution: res.clone(),
                    });
                }
                Err(e @ crate::net::NetError::Limited(_)) => return Err(Problem::Net(e)),
                Err(e) => last = Some(Problem::Net(e)),
            }
        }
        if !links.is_empty() && seen == links.len() && !used_public {
            *page += 1;
            continue;
        }
        break;
    }
    Err(last.unwrap_or(Problem::NoNew))
}

struct Daemon {
    settings: Settings,
    state: State,
    tx: Sender<Msg>,
    tray: Option<Tray>,
    tile: crate::tile::Writer,
    watcher: Option<String>,
    /// A download runs (one at a time).
    working: bool,
    /// "next" came while the next picture was still downloading.
    want_next: bool,
    /// Unix seconds of the last change asked for (the timer waits 5 minutes after a failed one).
    tried_at: u64,
}

impl Daemon {
    fn info(&self) -> tray::Info {
        tray::Info {
            current: self.state.current.as_ref().map(|p| p.title.clone()),
            auto_change: self.settings.auto_change,
            has_page: self.state.current.is_some(),
        }
    }

    fn publish(&mut self) {
        self.state.next_change = if self.settings.auto_change {
            let due = self
                .state
                .set_at
                .map_or(0, |t| t + self.settings.interval_minutes as u64 * 60);
            Some(due.max(self.tried_at + 300))
        } else {
            None
        };
        self.state.save();
        self.tile.update(&self.state);
        if let Some(t) = &self.tray {
            t.update(self.info(), false);
        }
    }

    /// Downloads the next picture in the background, unless one is there or a download runs.
    fn prefetch(&mut self) {
        let key = self.settings.source_key();
        if self.state.key != key {
            self.state.key = key.clone();
            self.state.page = 1;
            self.state.next = None;
        }
        if self.working || self.state.next.as_ref().is_some_and(Pic::exists) {
            return;
        }
        self.working = true;
        self.state.busy = if self.want_next {
            Busy::Switching
        } else {
            Busy::Prefetching
        };
        let s = self.settings.clone();
        let mut page = self.state.page.max(1);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let r = fetch(&s, &mut page);
            let _ = tx.send(Msg::Fetched(r, s.source_key(), page));
        });
    }

    fn apply(&mut self, pic: Pic, from_pool: bool) {
        match crate::desktop::set_wallpaper(&pic.path, self.settings.fit) {
            Ok(()) => {
                self.state.current = Some(pic);
                self.state.set_at = Some(store::now());
                self.state.from_pool = from_pool;
                if !from_pool {
                    self.state.problem = None;
                }
            }
            Err(e) => self.state.problem = Some(Problem::Desktop(e)),
        }
        let keep: Vec<PathBuf> = [&self.state.current, &self.state.next]
            .into_iter()
            .flatten()
            .map(|p| p.path.clone())
            .collect();
        store::prune(&keep.iter().map(PathBuf::as_path).collect::<Vec<_>>());
    }

    /// A picture of the pool other than the current one.
    fn pick_from_pool(&self) -> Option<Pic> {
        let cur = self.state.current.as_ref().map(|p| p.path.clone());
        let list: Vec<PathBuf> = store::pool()
            .into_iter()
            .filter(|p| Some(p) != cur.as_ref())
            .collect();
        if list.is_empty() {
            return None;
        }
        let i = (store::now() as usize ^ std::process::id() as usize).wrapping_mul(2654435761)
            % list.len();
        Some(store::pic_of(&list[i]))
    }

    fn next(&mut self) {
        self.tried_at = store::now();
        if let Some(p) = self.state.next.take().filter(Pic::exists) {
            self.apply(p, false);
            self.prefetch();
        } else {
            self.want_next = true;
            self.prefetch();
            self.state.busy = Busy::Switching;
        }
        self.publish();
    }

    fn reload(&mut self) {
        let old = std::mem::replace(&mut self.settings, Settings::load());
        let relabel = old.language != self.settings.language;
        if relabel {
            crate::settings::init_language(&self.settings);
        }
        let refit = old.fit != self.settings.fit;
        if refit
            && let Some(p) = self.state.current.clone().filter(Pic::exists)
            && let Err(e) = crate::desktop::set_wallpaper(&p.path, self.settings.fit)
        {
            self.state.problem = Some(Problem::Desktop(e));
        }
        if old.source_key() != self.settings.source_key() {
            self.state.problem = None;
        }
        self.prefetch();
        self.publish();
        if let Some(t) = &self.tray {
            t.update(self.info(), relabel);
        }
    }

    fn fetched(&mut self, r: Result<Pic, Problem>, key: String, page: u32) {
        self.working = false;
        self.state.busy = Busy::Idle;
        if key != self.settings.source_key() {
            // the source changed meanwhile: the picture stays in the pool, a new one comes
            self.prefetch();
            self.publish();
            return;
        }
        self.state.page = page;
        match r {
            Ok(p) => {
                // the desktop's refusal stays until a picture is set
                if !matches!(self.state.problem, Some(Problem::Desktop(_))) {
                    self.state.problem = None;
                }
                if std::mem::take(&mut self.want_next) {
                    self.apply(p, false);
                    self.prefetch();
                } else {
                    self.state.next = Some(p);
                }
            }
            Err(e) => {
                self.state.problem = Some(e);
                if std::mem::take(&mut self.want_next)
                    && let Some(p) = self.pick_from_pool()
                {
                    let problem = self.state.problem.clone();
                    self.apply(p, true);
                    if self.state.problem.is_none() {
                        self.state.problem = problem;
                    }
                }
            }
        }
        self.publish();
    }

    fn handle(&mut self, c: Cmd) -> bool {
        match c {
            Cmd::Next => self.next(),
            Cmd::Reload => self.reload(),
            Cmd::Quit => return false,
            Cmd::ToggleAuto => {
                self.settings.auto_change = !self.settings.auto_change;
                self.settings.save();
                self.publish();
            }
            Cmd::OpenWindow => {
                if !w11ui::instance::forward(crate::APP_ID, &[])
                    && let Ok(exe) = std::env::current_exe()
                {
                    use std::os::unix::process::CommandExt;
                    let _ = std::process::Command::new(exe).process_group(0).spawn();
                }
            }
            Cmd::OpenFolder => crate::desktop::open(&store::pool_dir().to_string_lossy()),
            Cmd::OpenPage => {
                if let Some(p) = &self.state.current {
                    crate::desktop::open(&feed::page_url(&p.slug));
                }
            }
            Cmd::Ping => {}
        }
        true
    }

    /// Seconds until the timer is due (None: off).
    fn due_in(&self) -> Option<u64> {
        self.state
            .next_change
            .map(|t| t.saturating_sub(store::now()))
    }
}

fn listen(tx: Sender<Msg>) -> std::io::Result<()> {
    let path = socket();
    std::fs::create_dir_all(path.parent().unwrap())?;
    let _ = std::fs::remove_file(&path);
    let l = UnixListener::bind(&path)?;
    std::thread::Builder::new()
        .name("ipc".into())
        .spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
                let mut buf = String::new();
                if s.read_to_string(&mut buf).is_err() {
                    continue;
                }
                let ok = match Cmd::parse(&buf) {
                    Some(c) => tx.send(Msg::Cmd(c)).is_ok(),
                    None => false,
                };
                let _ = s.write_all(if ok { b"ok\n" } else { b"?\n" });
            }
        })?;
    Ok(())
}

/// Runs the service until `quit` (or the tray's Quit).
pub fn run() -> i32 {
    if running() {
        eprintln!("{}", tr!("cli.already"));
        return 0;
    }
    let settings = Settings::load();
    crate::settings::init_language(&settings);
    let (tx, rx): (Sender<Msg>, Receiver<Msg>) = channel();
    if let Err(e) = listen(tx.clone()) {
        eprintln!("wslides: {e}");
        return 1;
    }
    let mut state = State::load();
    state.busy = Busy::Idle;
    if state.next.as_ref().is_some_and(|p| !p.exists()) {
        state.next = None;
    }
    let mut d = Daemon {
        settings,
        state,
        tx: tx.clone(),
        tray: None,
        tile: crate::tile::Writer::start(),
        watcher: None,
        working: false,
        want_next: false,
        tried_at: 0,
    };
    match Tray::start(tx, d.info()) {
        Ok(t) => {
            d.watcher = t.watcher();
            d.tray = Some(t);
        }
        Err(e) => eprintln!("tray: {e}"),
    }
    d.publish();
    d.prefetch();
    d.publish();
    let mut last_watch = std::time::Instant::now();
    loop {
        let wait = d.due_in().map_or(60, |s| s.clamp(1, 60));
        match rx.recv_timeout(Duration::from_secs(wait)) {
            Ok(Msg::Cmd(c)) => {
                if !d.handle(c) {
                    break;
                }
            }
            Ok(Msg::Fetched(r, key, page)) => d.fetched(r, key, page),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => break,
        }
        // the timer (wall clock, so a suspended machine catches up when it wakes)
        if d.due_in() == Some(0) && d.state.busy != Busy::Switching {
            d.next();
        }
        // Plasma restarted: the new tray does not know the icon
        if last_watch.elapsed() > Duration::from_secs(30) {
            last_watch = std::time::Instant::now();
            if let Some(t) = &d.tray {
                let w = t.watcher();
                if w.is_some() && w != d.watcher {
                    t.register();
                }
                d.watcher = w;
            }
        }
    }
    d.state.busy = Busy::Idle;
    d.state.next_change = None;
    d.state.save();
    let _ = std::fs::remove_file(socket());
    d.tile.finish(&d.state);
    0
}
