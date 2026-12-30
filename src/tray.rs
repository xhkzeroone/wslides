//! The tray icon of the background service: a StatusNotifierItem (KDE, and GNOME with the
//! AppIndicator extension) with its menu over `com.canonical.dbusmenu`.
//!
//! Left click opens the window, middle click shows the next picture, right click the menu.

use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Type, Value};

use crate::daemon::{Cmd, Msg};

const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";

/// What the tray shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    /// Name of the picture on the desktop.
    pub current: Option<String>,
    pub auto_change: bool,
    pub has_page: bool,
}

type Pixmaps = Vec<(i32, i32, Vec<u8>)>;

struct Shared {
    info: Info,
    revision: u32,
}

struct Item {
    tx: Sender<Msg>,
    shared: Arc<Mutex<Shared>>,
    pixmaps: Pixmaps,
}

#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    #[zbus(property)]
    fn category(&self) -> String {
        "ApplicationStatus".into()
    }
    #[zbus(property)]
    fn id(&self) -> String {
        crate::APP_ID.into()
    }
    #[zbus(property)]
    fn title(&self) -> String {
        tr!("app.name")
    }
    #[zbus(property)]
    fn status(&self) -> String {
        "Active".into()
    }
    #[zbus(property)]
    fn window_id(&self) -> i32 {
        0
    }
    #[zbus(property)]
    fn icon_name(&self) -> String {
        crate::APP_ID.into()
    }
    /// For a session where the icon is not installed (cargo run).
    #[zbus(property)]
    fn icon_pixmap(&self) -> Pixmaps {
        self.pixmaps.clone()
    }
    #[zbus(property)]
    fn overlay_icon_name(&self) -> String {
        String::new()
    }
    #[zbus(property)]
    fn attention_icon_name(&self) -> String {
        String::new()
    }
    #[zbus(property)]
    fn tool_tip(&self) -> (String, Pixmaps, String, String) {
        let s = self.shared.lock().unwrap();
        let body = match &s.info.current {
            Some(t) => t.clone(),
            None => tr!("tray.none"),
        };
        (crate::APP_ID.into(), vec![], tr!("app.name"), body)
    }
    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn menu(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from(MENU_PATH).unwrap()
    }

    fn activate(&self, _x: i32, _y: i32) {
        let _ = self.tx.send(Msg::Cmd(Cmd::OpenWindow));
    }
    fn secondary_activate(&self, _x: i32, _y: i32) {
        let _ = self.tx.send(Msg::Cmd(Cmd::Next));
    }
    fn context_menu(&self, _x: i32, _y: i32) {}
    fn scroll(&self, _delta: i32, _orientation: String) {}
}

// --- menu -------------------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Entry {
    Action(i32, &'static str, Cmd),
    Check(i32, &'static str, Cmd),
    Separator(i32),
}

fn entries() -> [Entry; 8] {
    [
        Entry::Action(1, "tray.next", Cmd::Next),
        Entry::Action(2, "tray.open", Cmd::OpenWindow),
        Entry::Separator(3),
        Entry::Check(4, "tray.auto", Cmd::ToggleAuto),
        Entry::Action(5, "tray.folder", Cmd::OpenFolder),
        Entry::Action(6, "tray.page", Cmd::OpenPage),
        Entry::Separator(7),
        Entry::Action(8, "tray.quit", Cmd::Quit),
    ]
}

fn id_of(e: &Entry) -> i32 {
    match *e {
        Entry::Action(i, ..) | Entry::Check(i, ..) | Entry::Separator(i) => i,
    }
}

/// Every property is sent, defaults too: libdbusmenuqt keeps the old value of a missing key.
fn props(e: &Entry, info: &Info) -> HashMap<String, Value<'static>> {
    let mut m: HashMap<String, Value<'static>> = HashMap::new();
    m.insert("visible".into(), Value::from(true));
    match *e {
        Entry::Separator(_) => {
            m.insert("type".into(), Value::from("separator"));
        }
        Entry::Action(_, key, cmd) | Entry::Check(_, key, cmd) => {
            m.insert("type".into(), Value::from("standard"));
            m.insert("label".into(), Value::from(tr!(key)));
            let enabled = !matches!(cmd, Cmd::OpenPage) || info.has_page;
            m.insert("enabled".into(), Value::from(enabled));
            let icon = match cmd {
                Cmd::Next => "go-next",
                Cmd::OpenWindow => crate::APP_ID,
                Cmd::OpenFolder => "folder-pictures",
                Cmd::OpenPage => "internet-web-browser",
                Cmd::Quit => "application-exit",
                _ => "",
            };
            m.insert("icon-name".into(), Value::from(icon));
            if matches!(e, Entry::Check(..)) {
                m.insert("toggle-type".into(), Value::from("checkmark"));
                m.insert(
                    "toggle-state".into(),
                    Value::from(i32::from(info.auto_change)),
                );
            }
        }
    }
    m
}

fn filtered(
    mut m: HashMap<String, Value<'static>>,
    names: &[String],
) -> HashMap<String, Value<'static>> {
    if !names.is_empty() {
        m.retain(|k, _| names.iter().any(|f| f == k));
    }
    m
}

#[derive(Serialize, Type)]
struct Layout(i32, HashMap<String, Value<'static>>, Vec<Value<'static>>);

struct Menu {
    tx: Sender<Msg>,
    shared: Arc<Mutex<Shared>>,
}

#[zbus::interface(name = "com.canonical.dbusmenu")]
impl Menu {
    fn get_layout(
        &self,
        parent_id: i32,
        recursion_depth: i32,
        property_names: Vec<String>,
    ) -> (u32, Layout) {
        let s = self.shared.lock().unwrap();
        if parent_id != 0 {
            let props = entries()
                .iter()
                .find(|e| id_of(e) == parent_id)
                .map(|e| filtered(props(e, &s.info), &property_names))
                .unwrap_or_default();
            return (s.revision, Layout(parent_id, props, vec![]));
        }
        let mut root = HashMap::new();
        root.insert("children-display".to_string(), Value::from("submenu"));
        let children = if recursion_depth == 0 {
            vec![]
        } else {
            entries()
                .iter()
                .map(|e| {
                    Value::from((
                        id_of(e),
                        filtered(props(e, &s.info), &property_names),
                        Vec::<Value<'static>>::new(),
                    ))
                })
                .collect()
        };
        (s.revision, Layout(0, root, children))
    }

    fn get_group_properties(
        &self,
        ids: Vec<i32>,
        property_names: Vec<String>,
    ) -> Vec<(i32, HashMap<String, Value<'static>>)> {
        let s = self.shared.lock().unwrap();
        entries()
            .iter()
            .filter(|e| ids.is_empty() || ids.contains(&id_of(e)))
            .map(|e| (id_of(e), filtered(props(e, &s.info), &property_names)))
            .collect()
    }

    fn get_property(&self, id: i32, name: String) -> zbus::fdo::Result<OwnedValue> {
        let s = self.shared.lock().unwrap();
        let e = entries()
            .into_iter()
            .find(|e| id_of(e) == id)
            .ok_or_else(|| zbus::fdo::Error::InvalidArgs("id".into()))?;
        let v = props(&e, &s.info).remove(&name).unwrap_or(Value::from(""));
        OwnedValue::try_from(v).map_err(|e| zbus::fdo::Error::Failed(e.to_string()))
    }

    fn event(&self, id: i32, event_id: String, _data: OwnedValue, _timestamp: u32) {
        if event_id != "clicked" {
            return;
        }
        for e in entries() {
            match e {
                Entry::Action(i, _, cmd) | Entry::Check(i, _, cmd) if i == id => {
                    let _ = self.tx.send(Msg::Cmd(cmd));
                }
                _ => {}
            }
        }
    }

    fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
        for (id, ev, data, ts) in events {
            self.event(id, ev, data, ts);
        }
        vec![]
    }

    fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        (vec![], vec![])
    }

    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }
    #[zbus(property)]
    fn text_direction(&self) -> String {
        "ltr".into()
    }
    #[zbus(property)]
    fn status(&self) -> String {
        "normal".into()
    }
    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        vec![]
    }
}

// --- icon -------------------------------------------------------------------------------------

/// The app icon as ARGB32 (network byte order) at 22, 32 and 44 px.
fn pixmaps() -> Pixmaps {
    let svg = include_bytes!("../assets/wslides.svg");
    let Ok(tree) = resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default()) else {
        return vec![];
    };
    let mut out = vec![];
    for size in [22u32, 32, 44] {
        let Some(mut pm) = resvg::tiny_skia::Pixmap::new(size, size) else {
            continue;
        };
        let k = size as f32 / tree.size().width();
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::from_scale(k, k),
            &mut pm.as_mut(),
        );
        let mut argb = Vec::with_capacity((size * size * 4) as usize);
        for p in pm.pixels() {
            let c = p.demultiply();
            argb.extend_from_slice(&[c.alpha(), c.red(), c.green(), c.blue()]);
        }
        out.push((size as i32, size as i32, argb));
    }
    out
}

// --- public -----------------------------------------------------------------------------------

pub struct Tray {
    conn: zbus::blocking::Connection,
    shared: Arc<Mutex<Shared>>,
    name: String,
}

impl Tray {
    /// Puts the icon in the tray. `Err` when there is no session bus.
    pub fn start(tx: Sender<Msg>, info: Info) -> zbus::Result<Tray> {
        let shared = Arc::new(Mutex::new(Shared { info, revision: 1 }));
        let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
        let item = Item {
            tx: tx.clone(),
            shared: shared.clone(),
            pixmaps: pixmaps(),
        };
        let menu = Menu {
            tx,
            shared: shared.clone(),
        };
        let conn = zbus::blocking::connection::Builder::session()?
            .name(name.as_str())?
            .serve_at(ITEM_PATH, item)?
            .serve_at(MENU_PATH, menu)?
            .build()?;
        let tray = Tray { conn, shared, name };
        tray.register();
        Ok(tray)
    }

    /// Tells the tray (StatusNotifierWatcher) about the icon; again after Plasma restarted.
    pub fn register(&self) {
        let r = self.conn.call_method(
            Some("org.kde.StatusNotifierWatcher"),
            "/StatusNotifierWatcher",
            Some("org.kde.StatusNotifierWatcher"),
            "RegisterStatusNotifierItem",
            &(self.name.as_str(),),
        );
        if let Err(e) = r {
            eprintln!("tray: {e}");
        }
    }

    /// The watcher's unique name, to notice a restart of the panel.
    pub fn watcher(&self) -> Option<String> {
        let reply = self
            .conn
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "GetNameOwner",
                &("org.kde.StatusNotifierWatcher",),
            )
            .ok()?;
        reply.body().deserialize::<String>().ok()
    }

    /// New tooltip, check mark or language.
    pub fn update(&self, info: Info, relabel: bool) {
        let rev = {
            let mut s = self.shared.lock().unwrap();
            if s.info == info && !relabel {
                return;
            }
            s.info = info;
            s.revision += 1;
            s.revision
        };
        let none = None::<zbus::names::BusName<'_>>;
        let _ = self.conn.emit_signal(
            none.clone(),
            ITEM_PATH,
            "org.kde.StatusNotifierItem",
            "NewToolTip",
            &(),
        );
        if relabel {
            let _ = self.conn.emit_signal(
                none.clone(),
                ITEM_PATH,
                "org.kde.StatusNotifierItem",
                "NewTitle",
                &(),
            );
        }
        let _ = self.conn.emit_signal(
            none,
            MENU_PATH,
            "com.canonical.dbusmenu",
            "LayoutUpdated",
            &(rev, 0i32),
        );
    }
}
