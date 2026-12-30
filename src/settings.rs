//! Preferences (`~/.config/wslides/settings.json`), shared by the window and the background
//! service. The window writes them; the service reads them again when told to (`reload`).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::feed::Mode;

/// How the picture fills the screen.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Placement {
    #[default]
    Fill,
    Fit,
    Stretch,
    Center,
    Tile,
}

impl Placement {
    pub const ALL: [Placement; 5] = [
        Placement::Fill,
        Placement::Fit,
        Placement::Stretch,
        Placement::Center,
        Placement::Tile,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Placement::Fill => "fill",
            Placement::Fit => "fit",
            Placement::Stretch => "stretch",
            Placement::Center => "center",
            Placement::Tile => "tile",
        }
    }

    pub fn parse(s: &str) -> Option<Placement> {
        Placement::ALL
            .into_iter()
            .find(|f| f.key().eq_ignore_ascii_case(s.trim()))
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub mode: Mode,
    pub category: String,
    /// WallpapersWide user name, for `Mode::Favorites`.
    pub user: String,
    /// "auto" or "WxH".
    pub resolution: String,
    pub fit: Placement,
    /// Change the picture on a timer.
    pub auto_change: bool,
    pub interval_minutes: u32,
    /// Start the background service (tray icon) at login.
    pub autostart: bool,
    /// Language code; empty = from the environment.
    pub language: String,
    /// The pane "Source" on the right of the window is open.
    pub source_pane: bool,
    /// Random id sent as the `DSID` header (made on the first run).
    pub dsid: String,
}

pub const INTERVALS: [u32; 9] = [5, 10, 15, 30, 60, 120, 360, 720, 1440];
pub const RESOLUTIONS: [&str; 8] = [
    "1920x1080",
    "1920x1200",
    "2560x1080",
    "2560x1440",
    "2560x1600",
    "3440x1440",
    "3840x2160",
    "5120x2880",
];

impl Default for Settings {
    fn default() -> Self {
        Settings {
            mode: Mode::Top,
            category: "Nature".into(),
            user: String::new(),
            resolution: "auto".into(),
            fit: Placement::Fill,
            auto_change: true,
            interval_minutes: 30,
            autostart: false,
            language: String::new(),
            source_pane: true,
            dsid: String::new(),
        }
    }
}

pub fn dir() -> PathBuf {
    w11ui::xdg::config_home().join(crate::APP_ID)
}

fn path() -> PathBuf {
    dir().join("settings.json")
}

impl Settings {
    pub fn load() -> Self {
        let mut s = match std::fs::read(path()) {
            Ok(b) => serde_json::from_slice(&b).unwrap_or_default(),
            // the `~/.config/wallslides/config.ini` of WallSlides 0.0.1, if there is one
            Err(_) => Self::from_ini().unwrap_or_default(),
        };
        s.interval_minutes = s.interval_minutes.clamp(1, 10080);
        if s.dsid.len() != 32 {
            s.dsid = new_dsid();
            s.save();
        }
        s
    }

    pub fn save(&self) {
        let p = path();
        let _ = std::fs::create_dir_all(dir());
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let tmp = p.with_extension("json.tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(&tmp, &p);
            }
        }
    }

    /// The time the file was written last (the service reloads when it changes).
    pub fn stamp() -> Option<std::time::SystemTime> {
        std::fs::metadata(path()).and_then(|m| m.modified()).ok()
    }

    fn from_ini() -> Option<Self> {
        let old = w11ui::xdg::config_home()
            .join("wallslides")
            .join("config.ini");
        let text = std::fs::read_to_string(old).ok()?;
        let mut s = Settings::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim();
            match k.trim() {
                "mode" => s.mode = Mode::parse(v).unwrap_or_default(),
                "category" => s.category = v.into(),
                "username" => s.user = v.into(),
                "resolution" => s.resolution = v.into(),
                "style" => s.fit = Placement::parse(v).unwrap_or_default(),
                "interval_minutes" => s.interval_minutes = v.parse().unwrap_or(30),
                "auto_change" => s.auto_change = v == "true" || v == "1",
                "autostart" => s.autostart = v == "true" || v == "1",
                "lang" => s.language = v.into(),
                "dsid" => s.dsid = v.into(),
                _ => {}
            }
        }
        Some(s)
    }

    pub fn source(&self) -> crate::feed::Source<'_> {
        crate::feed::Source {
            mode: self.mode,
            category: &self.category,
            user: &self.user,
        }
    }

    /// The resolution asked for, the screen's when "auto".
    pub fn resolution(&self) -> String {
        if crate::feed::parse_resolution(&self.resolution).is_some() {
            return self.resolution.trim().to_string();
        }
        let (w, h) = crate::desktop::screen_size().unwrap_or((1920, 1080));
        format!("{w}x{h}")
    }

    /// What decides which pictures come (a change empties the prepared next picture).
    pub fn source_key(&self) -> String {
        format!(
            "{}|{}|{}|{}",
            self.mode.key(),
            self.category,
            self.user.trim(),
            self.resolution()
        )
    }
}

fn new_dsid() -> String {
    let mut b = [0u8; 16];
    let ok = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut b))
        .is_ok();
    if !ok {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64;
        let x = crate::feed::fnv1a(&t.to_le_bytes()) ^ std::process::id() as u64;
        b[..8].copy_from_slice(&x.to_le_bytes());
        b[8..].copy_from_slice(&crate::feed::fnv1a(&x.to_le_bytes()).to_le_bytes());
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn init_language(s: &Settings) {
    let codes: Vec<&str> = w11ui::i18n::LANGUAGES.iter().map(|(c, _)| *c).collect();
    let lang = if codes.contains(&s.language.as_str()) {
        s.language.clone()
    } else {
        w11ui::i18n::detect(&codes)
    };
    w11ui::i18n::set(&lang);
}

/// `~/.config/autostart/wallslides.desktop`: starts the background service at login.
pub fn set_autostart(on: bool) {
    let p = w11ui::xdg::config_home()
        .join("autostart")
        .join(format!("{}.desktop", crate::APP_ID));
    if !on {
        let _ = std::fs::remove_file(p);
        return;
    }
    let exe = std::env::current_exe()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_else(|_| crate::APP_ID.into());
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=WSlides\nComment={}\nExec=\"{exe}\" --daemon\nIcon={}\nTerminal=false\nX-GNOME-Autostart-enabled=true\nX-KDE-autostart-phase=2\n",
        tr!("app.comment"),
        crate::APP_ID
    );
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let _ = std::fs::write(p, text);
}
