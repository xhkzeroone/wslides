//! Actions and the menus: the in-window menu bar and the Plasma global menu share the same list.
//! What need not be on screen lives here (fit, start at sign-in, language); the source and the
//! timer are in the pane "Source" of the window.

use w11ui::MenuItem as M;
use w11ui::ctxmenu;
use w11ui::icons::Icon;

use crate::feed::{self, Mode};
use crate::settings::{Placement, Settings};

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Next,
    OpenFolder,
    OpenPage,
    CloseWindow,
    /// Stops the background service too.
    Quit,
    SetPlacement(Placement),
    ToggleAutostart,
    ToggleSourcePane,
    /// Empty = the system's.
    SetLanguage(String),
    About,
}

/// One entry of the menus.
pub enum Entry {
    Item {
        label: String,
        action: Action,
        keys: &'static [&'static str],
        enabled: bool,
        icon: Option<(Icon, &'static str)>,
        check: Option<bool>,
    },
    Sub {
        label: String,
        children: Vec<Entry>,
    },
    Sep,
}

fn item(label: String, action: Action, keys: &'static [&'static str]) -> Entry {
    Entry::Item {
        label,
        action,
        keys,
        enabled: true,
        icon: None,
        check: None,
    }
}

impl Entry {
    fn enabled(mut self, e: bool) -> Self {
        if let Entry::Item { enabled, .. } = &mut self {
            *enabled = e;
        }
        self
    }
    fn checked(mut self, c: bool) -> Self {
        if let Entry::Item { check, .. } = &mut self {
            *check = Some(c);
        }
        self
    }
    /// The icon of the same command on the toolbar, and its name in the icon theme.
    fn icon(mut self, i: Icon, theme: &'static str) -> Self {
        if let Entry::Item { icon, .. } = &mut self {
            *icon = Some((i, theme));
        }
        self
    }
}

fn sub(label: String, children: Vec<Entry>) -> Entry {
    Entry::Sub { label, children }
}

/// Shortcut text as shown in the in-window menu ("Ctrl+W").
pub fn keys_text(keys: &[&str]) -> String {
    keys.iter()
        .map(|k| match *k {
            "Control" => "Ctrl".to_string(),
            k if k.len() == 1 => k.to_uppercase(),
            k => k.to_string(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

pub fn mode_name(m: Mode) -> String {
    let key = format!("mode.{}", m.key());
    tr!(&key)
}

/// The category in the language of the window ("Black and White" → "Đen trắng").
pub fn cat_name(c: &str) -> String {
    let key = format!("cat.{}", feed::category_slug(c).unwrap_or_default());
    let t = tr!(&key);
    if t == key { c.to_string() } else { t }
}

pub fn placement_name(f: Placement) -> String {
    let key = format!("fit.{}", f.key());
    tr!(&key)
}

pub fn interval_name(min: u32) -> String {
    if min >= 1440 && min.is_multiple_of(1440) {
        tr!("interval.days", n = min / 1440)
    } else if min >= 60 && min.is_multiple_of(60) {
        tr!("interval.hours", n = min / 60)
    } else {
        tr!("interval.minutes", n = min)
    }
}

/// What the source is, in a few words ("Category: Nature").
pub fn source_name(s: &Settings) -> String {
    match s.mode {
        Mode::Category => format!("{}: {}", mode_name(s.mode), cat_name(&s.category)),
        Mode::Favorites if !s.user.trim().is_empty() => {
            format!("{}: {}", mode_name(s.mode), s.user.trim())
        }
        m => mode_name(m),
    }
}

pub fn build(s: &Settings, has_page: bool) -> Vec<(String, Vec<Entry>)> {
    use Action::*;
    let file = vec![
        item(tr!("act.next"), Next, &["F5"]).icon(Icon::Forward, "go-next"),
        item(tr!("act.folder"), OpenFolder, &[]).icon(Icon::Folder, "folder-pictures"),
        item(tr!("act.page"), OpenPage, &[])
            .icon(Icon::Link, "internet-web-browser")
            .enabled(has_page),
        Entry::Sep,
        item(tr!("act.close_window"), CloseWindow, &["Control", "w"])
            .icon(Icon::Close, "window-close"),
        item(tr!("act.quit"), Quit, &["Control", "q"]),
    ];

    let fits: Vec<Entry> = Placement::ALL
        .iter()
        .map(|f| item(placement_name(*f), SetPlacement(*f), &[]).checked(s.fit == *f))
        .collect();
    let wallpaper = vec![
        sub(tr!("set.fit"), fits),
        Entry::Sep,
        item(tr!("set.autostart"), ToggleAutostart, &[]).checked(s.autostart),
    ];

    let mut langs = vec![
        item(tr!("set.lang_system"), SetLanguage(String::new()), &[])
            .checked(s.language.is_empty()),
        Entry::Sep,
    ];
    langs.extend(w11ui::i18n::LANGUAGES.iter().map(|(c, n)| {
        item((*n).into(), SetLanguage(c.to_string()), &[]).checked(s.language == *c)
    }));
    let view = vec![
        item(tr!("pane.title"), ToggleSourcePane, &["Alt", "p"]).checked(s.source_pane),
        Entry::Sep,
        sub(tr!("set.language"), langs),
    ];
    let help = vec![item(tr!("act.about"), About, &["F1"]).icon(Icon::Info, "help-about")];
    vec![
        (tr!("menu.file"), file),
        (tr!("menu.wallpaper"), wallpaper),
        (tr!("menu.view"), view),
        (tr!("menu.help"), help),
    ]
}

/// Same menus for the Plasma global menu.
pub fn global(menus: &[(String, Vec<Entry>)]) -> Vec<M<Action>> {
    fn conv(e: &Entry) -> M<Action> {
        match e {
            Entry::Sep => M::separator(),
            Entry::Sub { label, children } => {
                M::submenu(label.clone(), children.iter().map(conv).collect())
            }
            Entry::Item {
                label,
                action,
                keys,
                enabled,
                icon,
                check,
            } => {
                let mut m = M::action(label.clone(), action.clone()).enabled(*enabled);
                if !keys.is_empty() {
                    m = m.shortcut(keys);
                }
                if let Some((_, theme)) = icon {
                    m = m.icon(theme);
                }
                if let Some(c) = check {
                    m = m.checked(*c);
                }
                m
            }
        }
    }
    menus
        .iter()
        .map(|(l, items)| M::submenu(l.clone(), items.iter().map(conv).collect()))
        .collect()
}

/// The entries in an in-window menu (`ctxmenu` rows; a ticked entry has the check in the icon
/// column).
pub fn entries_ui(ui: &mut egui::Ui, entries: &[Entry], out: &mut Vec<Action>) {
    for e in entries {
        match e {
            Entry::Sep => ctxmenu::separator(ui),
            Entry::Sub { label, children } => {
                ctxmenu::submenu(ui, None, label, |ui| entries_ui(ui, children, out));
            }
            Entry::Item {
                label,
                action,
                keys,
                enabled,
                icon,
                check,
            } => {
                let icon = match check {
                    Some(true) => Some(Icon::Check),
                    Some(false) => None,
                    None => icon.map(|(i, _)| i),
                };
                if ctxmenu::item(ui, icon, label, &keys_text(keys), *enabled).clicked() {
                    out.push(action.clone());
                    ui.close();
                }
            }
        }
    }
}

/// The ⋯ of the title bar (no menu bar in the window, `chrome::command_title_bar`): the entries
/// of every menu in one list, a line between two menus, without what the title bar shows already
/// (`skip`) nor Close window and Quit (the window's ×).
pub fn more_entries<'a>(menus: &'a [(String, Vec<Entry>)], skip: &[Action]) -> Vec<&'a Entry> {
    static SEP: Entry = Entry::Sep;
    let mut out: Vec<&Entry> = vec![];
    for (_, entries) in menus {
        if out.last().is_some_and(|e| !matches!(e, Entry::Sep)) {
            out.push(&SEP);
        }
        for e in entries {
            if let Entry::Item { action, .. } = e
                && (skip.contains(action) || matches!(action, Action::CloseWindow | Action::Quit))
            {
                continue;
            }
            // no line first, nor two lines in a row
            if matches!(e, Entry::Sep) && out.last().is_none_or(|l| matches!(l, Entry::Sep)) {
                continue;
            }
            out.push(e);
        }
    }
    while out.last().is_some_and(|e| matches!(e, Entry::Sep)) {
        out.pop();
    }
    out
}
