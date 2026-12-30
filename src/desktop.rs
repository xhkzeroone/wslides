//! The screen and the desktop: the size of the largest screen, and setting the wallpaper with the
//! tool of the desktop that runs (Plasma first).

use std::path::Path;
use std::process::{Command, Stdio};

use crate::settings::Placement;

/// Width and height of the largest connected screen (`/sys/class/drm/*/modes`: first line = the
/// preferred mode).
pub fn screen_size() -> Option<(u32, u32)> {
    let mut best: Option<(u32, u32)> = None;
    for e in std::fs::read_dir("/sys/class/drm").ok()?.flatten() {
        let p = e.path();
        if std::fs::read_to_string(p.join("status")).is_ok_and(|s| s.trim() != "connected") {
            continue;
        }
        let Ok(modes) = std::fs::read_to_string(p.join("modes")) else {
            continue;
        };
        let Some(first) = modes.lines().next() else {
            continue;
        };
        // "1920x1080" or "1920x1080i"
        let first = first.trim().trim_end_matches(|c: char| !c.is_ascii_digit());
        if let Some((w, h)) = crate::feed::parse_resolution(first)
            && best.is_none_or(|(bw, bh)| w as u64 * h as u64 > bw as u64 * bh as u64)
        {
            best = Some((w, h));
        }
    }
    best
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Desktop {
    Plasma,
    Gnome,
    Xfce,
    /// Sway, Hyprland, Niri… (swww or swaybg)
    Wlroots,
    /// Any other X11 window manager (feh)
    X11,
}

pub fn detect() -> Desktop {
    let de = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    from_env(&de, wayland)
}

fn from_env(de: &str, wayland: bool) -> Desktop {
    let has = |s: &str| de.split(':').any(|p| p == s);
    if has("kde") {
        Desktop::Plasma
    } else if has("gnome") || has("unity") || has("cinnamon") || has("x-cinnamon") || has("budgie")
    {
        Desktop::Gnome
    } else if has("xfce") {
        Desktop::Xfce
    } else if wayland {
        Desktop::Wlroots
    } else {
        Desktop::X11
    }
}

fn run(prog: &str, args: &[&str]) -> Result<(), String> {
    let out = Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("{prog}: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if msg.is_empty() {
            format!("{prog}: {}", out.status)
        } else {
            format!("{prog}: {msg}")
        })
    }
}

/// Sets `path` as the wallpaper of every screen.
pub fn set_wallpaper(path: &Path, fit: Placement) -> Result<(), String> {
    let p = path.to_string_lossy();
    match detect() {
        // a new file name each time: Plasma does not reload a path it already shows
        Desktop::Plasma => {
            let mode = match fit {
                Placement::Fill => "preserveAspectCrop",
                Placement::Fit => "preserveAspectFit",
                Placement::Stretch => "stretch",
                Placement::Center => "pad",
                Placement::Tile => "tile",
            };
            run("plasma-apply-wallpaperimage", &["--fill-mode", mode, &p])
        }
        Desktop::Gnome => {
            let uri = format!("file://{p}");
            let opt = match fit {
                Placement::Fill => "zoom",
                Placement::Fit => "scaled",
                Placement::Stretch => "stretched",
                Placement::Center => "centered",
                Placement::Tile => "wallpaper",
            };
            let schema = "org.gnome.desktop.background";
            run("gsettings", &["set", schema, "picture-uri", &uri])?;
            let _ = run("gsettings", &["set", schema, "picture-uri-dark", &uri]);
            run("gsettings", &["set", schema, "picture-options", opt])
        }
        Desktop::Xfce => {
            let style = match fit {
                Placement::Fill => "5",
                Placement::Fit => "4",
                Placement::Stretch => "3",
                Placement::Center => "1",
                Placement::Tile => "2",
            };
            let list = Command::new("xfconf-query")
                .args(["-c", "xfce4-desktop", "-l"])
                .output()
                .map_err(|e| format!("xfconf-query: {e}"))?;
            let props = String::from_utf8_lossy(&list.stdout).into_owned();
            let mut done = false;
            for prop in props.lines().filter(|l| l.ends_with("/last-image")) {
                run(
                    "xfconf-query",
                    &["-c", "xfce4-desktop", "-p", prop, "-s", &p],
                )?;
                let sp = prop.trim_end_matches("last-image").to_string() + "image-style";
                let _ = run(
                    "xfconf-query",
                    &["-c", "xfce4-desktop", "-p", &sp, "-s", style],
                );
                done = true;
            }
            if done {
                Ok(())
            } else {
                Err("xfconf-query: no /last-image property".into())
            }
        }
        Desktop::Wlroots => {
            let resize = match fit {
                Placement::Fill => "crop",
                Placement::Fit => "fit",
                Placement::Stretch => "stretch",
                Placement::Center | Placement::Tile => "no",
            };
            if run("swww", &["img", &p, "--resize", resize]).is_ok() {
                return Ok(());
            }
            let mode = match fit {
                Placement::Fill => "fill",
                Placement::Fit => "fit",
                Placement::Stretch => "stretch",
                Placement::Center => "center",
                Placement::Tile => "tile",
            };
            // swaybg keeps running: the one started before is replaced
            let _ = Command::new("pkill").args(["-x", "swaybg"]).status();
            Command::new("swaybg")
                .args(["-i", &p, "-m", mode])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("swww / swaybg: {e}"))
        }
        Desktop::X11 => {
            let flag = match fit {
                Placement::Fill => "--bg-fill",
                Placement::Fit => "--bg-max",
                Placement::Stretch => "--bg-scale",
                Placement::Center => "--bg-center",
                Placement::Tile => "--bg-tile",
            };
            run("feh", &["--no-fehbg", flag, &p])
        }
    }
}

/// Opens a folder or a web page with the desktop's default application.
pub fn open(target: &str) {
    let _ = Command::new("xdg-open")
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktops() {
        assert_eq!(from_env("kde", true), Desktop::Plasma);
        assert_eq!(from_env("ubuntu:gnome", true), Desktop::Gnome);
        assert_eq!(from_env("xfce", false), Desktop::Xfce);
        assert_eq!(from_env("hyprland", true), Desktop::Wlroots);
        assert_eq!(from_env("", false), Desktop::X11);
    }
}
