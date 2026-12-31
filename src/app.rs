//! The window: the frame of the w11ui apps without tabs (title bar, toolbar with the menu bar,
//! status bar), the wallpaper on the desktop and the next one in the body. The settings are in the
//! menus (in the window, or in Plasma's global menu); a change applies at once: the settings are
//! written and the background service is told to read them again.

use std::time::{Duration, Instant, SystemTime};

use egui::{Align, CornerRadius, FontId, Key, Layout, Rect, RichText, Sense, Stroke, Ui, vec2};
use w11ui::icons::{self, Icon};
use w11ui::tokens as tk;

use crate::daemon::{self, Cmd};
use crate::feed::{self, Mode};
use crate::menu::{self, Action, Entry};
use crate::settings::{self, Settings};
use crate::store::{Busy, Pic, State};

pub struct App {
    settings: Settings,
    /// What was written last (a difference = the user changed something this frame).
    saved: Settings,
    settings_stamp: Option<SystemTime>,
    state: State,
    state_stamp: Option<SystemTime>,
    last_poll: Instant,
    /// The service answered at the last check.
    service: bool,
    last_ping: Instant,
    /// The user name being typed (written on Enter or when the field loses focus).
    user_edit: String,
    about: bool,
    menu: Option<w11ui::GlobalMenu<Action>>,
    /// Actions from the global menu and the shortcuts, run at the start of the next frame.
    pending: Vec<Action>,
    instance: Option<w11ui::instance::Instance>,
    screen: String,
}

fn send_later(cmd: Cmd) {
    std::thread::spawn(move || {
        if !daemon::send(cmd) && daemon::ensure() {
            daemon::send(cmd);
        }
    });
}

/// "14:30" in local time.
fn clock(secs: u64) -> String {
    let tt = secs as libc::time_t;
    // SAFETY: localtime_r only writes into `tm`.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&tt, &mut tm) }.is_null() {
        return String::new();
    }
    let today = {
        let now = crate::store::now() as libc::time_t;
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

/// Width / height of the picture (16:9 when the name does not say).
fn aspect(p: &Pic) -> f32 {
    feed::parse_resolution(&p.resolution).map_or(16.0 / 9.0, |(w, h)| w as f32 / h as f32)
}

fn uri(p: &Pic) -> String {
    format!("file://{}", p.path.display())
}

/// Switch (design language **Switch**): 40 × 20, knob 12, the label 8 to the right; applies at once.
fn switch(ui: &mut Ui, on: &mut bool, label: &str) -> egui::Response {
    let c = tk::colors(ui.visuals());
    let g = ui.painter().layout_no_wrap(
        label.to_string(),
        FontId::proportional(tk::TEXT_BODY),
        c.text_primary,
    );
    let (rect, mut resp) = ui.allocate_exact_size(
        vec2(40.0 + tk::SPACE_8 + g.size().x, tk::CONTROL_H),
        Sense::click(),
    );
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let track = Rect::from_min_size(
            egui::pos2(rect.min.x, rect.center().y - 10.0),
            vec2(40.0, 20.0),
        );
        let p = ui.painter();
        let r = CornerRadius::same(10);
        let enabled = ui.is_enabled();
        if *on {
            let fill = if !enabled {
                c.text_disabled
            } else if resp.is_pointer_button_down_on() {
                c.accent_pressed
            } else if resp.hovered() {
                c.accent_hover
            } else {
                c.accent
            };
            p.rect_filled(track, r, fill);
            p.circle_filled(
                egui::pos2(track.max.x - 10.0, track.center().y),
                6.0,
                c.on_accent,
            );
        } else {
            let fill = if resp.hovered() && enabled {
                c.subtle_hover
            } else {
                egui::Color32::TRANSPARENT
            };
            let edge = if enabled {
                c.stroke_field
            } else {
                c.text_disabled
            };
            p.rect(
                track,
                r,
                fill,
                Stroke::new(1.0, edge),
                egui::StrokeKind::Inside,
            );
            p.circle_filled(
                egui::pos2(track.min.x + 10.0, track.center().y),
                6.0,
                if enabled {
                    c.text_secondary
                } else {
                    c.text_disabled
                },
            );
        }
        let col = if enabled {
            c.text_primary
        } else {
            c.text_disabled
        };
        p.galley(
            egui::pos2(
                track.max.x + tk::SPACE_8,
                rect.center().y - g.size().y / 2.0,
            ),
            g,
            col,
        );
        if resp.has_focus() {
            tk::paint_focus(ui, track, 10.0);
        }
    }
    resp
}

/// A label above its field (4 apart), the field the full width of the pane; rows 8 apart.
fn field(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    let c = tk::colors(ui.visuals());
    ui.label(RichText::new(label).color(if ui.is_enabled() {
        c.text_primary
    } else {
        c.text_disabled
    }));
    add(ui);
    ui.add_space(tk::SPACE_4);
}

fn combo(ui: &mut Ui, id: &str, text: String, add: impl FnOnce(&mut Ui)) {
    egui::ComboBox::from_id_salt(id)
        .width(ui.available_width())
        .height(360.0)
        .selected_text(text)
        .show_ui(ui, add);
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, settings: Settings) -> Self {
        let ctx = &cc.egui_ctx;
        w11ui::style::install(ctx, &w11ui::style::Options::default());
        let instance = w11ui::instance::Instance::listen(crate::APP_ID, ctx)
            .map_err(|e| eprintln!("instance: {e}"))
            .ok();
        // the service makes the downloads and keeps the tray icon after the window closes
        let service = daemon::ensure();
        let screen = crate::desktop::screen_size()
            .map_or_else(|| "1920x1080".into(), |(w, h)| format!("{w}x{h}"));
        App {
            user_edit: settings.user.clone(),
            saved: settings.clone(),
            settings,
            settings_stamp: Settings::stamp(),
            state: State::load(),
            state_stamp: State::stamp(),
            last_poll: Instant::now(),
            service,
            last_ping: Instant::now(),
            about: false,
            menu: w11ui::GlobalMenu::start(ctx)
                .map_err(|e| eprintln!("DBusMenu: {e}"))
                .ok(),
            pending: vec![],
            instance,
            screen,
        }
    }

    /// Reads `state.json` (and the settings, when the tray changed them) again.
    fn poll(&mut self) {
        if self.last_poll.elapsed() < Duration::from_millis(400) {
            return;
        }
        self.last_poll = Instant::now();
        let st = State::stamp();
        if st != self.state_stamp {
            self.state_stamp = st;
            self.state = State::load();
        }
        let ss = Settings::stamp();
        if ss != self.settings_stamp {
            self.settings_stamp = ss;
            let s = Settings::load();
            if s != self.saved {
                self.user_edit = s.user.clone();
                self.settings = s.clone();
                self.saved = s;
            }
        }
        if self.last_ping.elapsed() > Duration::from_secs(3) {
            self.last_ping = Instant::now();
            self.service = daemon::running();
        }
    }

    /// Writes what changed and tells the service.
    fn commit(&mut self) {
        if self.settings == self.saved {
            return;
        }
        if self.settings.autostart != self.saved.autostart {
            settings::set_autostart(self.settings.autostart);
        }
        if self.settings.language != self.saved.language {
            settings::init_language(&self.settings);
            if self.settings.autostart {
                settings::set_autostart(true);
            }
        }
        self.settings.save();
        self.settings_stamp = Settings::stamp();
        self.saved = self.settings.clone();
        send_later(Cmd::Reload);
    }

    fn next(&mut self) {
        self.state.busy = Busy::Switching;
        send_later(Cmd::Next);
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::Modifiers as M;
        let keys = [
            (M::NONE, Key::F5, Action::Next),
            (M::NONE, Key::F1, Action::About),
            (M::COMMAND, Key::W, Action::CloseWindow),
            (M::COMMAND, Key::Q, Action::Quit),
            (M::ALT, Key::P, Action::ToggleSourcePane),
        ];
        for (m, k, a) in keys {
            if ctx.input_mut(|i| i.consume_key(m, k)) {
                self.pending.push(a);
            }
        }
    }

    fn run(&mut self, ctx: &egui::Context, a: Action) {
        let s = &mut self.settings;
        match a {
            Action::Next => self.next(),
            Action::OpenFolder => crate::desktop::open(&crate::store::pool_dir().to_string_lossy()),
            Action::OpenPage => {
                if let Some(p) = &self.state.current {
                    crate::desktop::open(&feed::page_url(&p.slug));
                }
            }
            Action::CloseWindow => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Action::Quit => {
                daemon::send(Cmd::Quit);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Action::SetPlacement(f) => s.fit = f,
            Action::ToggleSourcePane => s.source_pane = !s.source_pane,
            Action::ToggleAutostart => s.autostart = !s.autostart,
            Action::SetLanguage(l) => s.language = l,
            Action::About => self.about = true,
        }
    }

    fn tool_bar(&mut self, ui: &mut Ui, menus: &[(String, Vec<Entry>)], out: &mut Vec<Action>) {
        let global = self.menu.as_ref().is_some_and(|m| m.is_shown());
        // toolbar 36, 12 at both ends (no sidebar); the commands on the right are laid out first,
        // the menu bar gets what is left (rule "Khoảng cách" §5)
        egui::Panel::top("toolbar")
            .exact_size(tk::TOOLBAR_H)
            .frame(
                egui::Frame::new()
                    .fill(ui.visuals().panel_fill)
                    .inner_margin(tk::margin_bar_single()),
            )
            .show_separator_line(true)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = tk::SPACE_2;
                        // the pane's button: last on the right, on when the pane is open
                        let tip = format!("{} (Alt+P)", tr!("pane.title"));
                        if icons::button(ui, Icon::PreviewPane, &tip, self.settings.source_pane)
                            .clicked()
                        {
                            out.push(Action::ToggleSourcePane);
                        }
                        // two groups: 6, the 1 × 16 line, 6
                        ui.add_space(tk::SPACE_4);
                        tk::vsep(ui);
                        ui.add_space(tk::SPACE_4);
                        let page = self.state.current.is_some();
                        let r = ui
                            .add_enabled_ui(page, |ui| {
                                icons::text_button(ui, Icon::Link, &tr!("act.page"), false)
                            })
                            .inner;
                        if r.clicked() {
                            out.push(Action::OpenPage);
                        }
                        if icons::text_button(ui, Icon::Folder, &tr!("act.folder"), false).clicked()
                        {
                            out.push(Action::OpenFolder);
                        }
                        let busy = self.state.busy == Busy::Switching;
                        let next = ui
                            .add_enabled_ui(!busy, |ui| {
                                icons::text_button(ui, Icon::Forward, &tr!("act.next"), false)
                            })
                            .inner;
                        if next
                            .on_hover_text(format!("{} (F5)", tr!("act.next")))
                            .clicked()
                        {
                            out.push(Action::Next);
                        }
                        if !global {
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                // the menus keep the usual 8 between them, not the buttons' 2
                                ui.spacing_mut().item_spacing.x = tk::SPACE_8;
                                egui::MenuBar::new().ui(ui, |ui| {
                                    for (label, entries) in menus {
                                        ui.menu_button(label.as_str(), |ui| {
                                            w11ui::ctxmenu::begin(ui);
                                            menu::entries_ui(ui, entries, out);
                                        });
                                    }
                                });
                            });
                        }
                    });
                });
            });
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        w11ui::chrome::status_bar(ui, "status", |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let res = self.settings.resolution();
                ui.label(res.replace('x', " × "));
                tk::vsep(ui);
                ui.label(menu::source_name(&self.settings));
                tk::vsep(ui);
                let when = match self.state.next_change {
                    Some(t) if self.settings.auto_change => tr!("status.next_at", time = clock(t)),
                    _ => tr!("status.manual"),
                };
                ui.label(when);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let c = tk::colors(ui.visuals());
                    match self.state.busy {
                        Busy::Switching | Busy::Prefetching => {
                            ui.spacing_mut().item_spacing.x = tk::SPACE_8;
                            ui.add(egui::Spinner::new().size(14.0));
                            ui.label(if self.state.busy == Busy::Switching {
                                tr!("status.switching")
                            } else {
                                tr!("status.prefetching")
                            });
                        }
                        Busy::Idle => {
                            if !self.service {
                                ui.label(RichText::new(tr!("status.no_service")).color(c.warning));
                            } else if let Some(n) = self.state.next.as_ref().filter(|p| p.exists())
                            {
                                ui.label(tr!("status.ready", name = n.title));
                            } else if let Some(p) = &self.state.problem {
                                ui.label(p.describe());
                            } else {
                                ui.label(tr!("status.idle"));
                            }
                        }
                    }
                });
            });
        });
    }

    /// The pane "Source" (design language **Pane**: 300 (220–520), margin 12, header row 30 with
    /// the title and × at the end): what the pictures are, and when they change.
    fn pane(&mut self, ui: &mut Ui, out: &mut Vec<Action>) {
        if !self.settings.source_pane {
            return;
        }
        egui::Panel::right("source")
            .resizable(true)
            .default_size(tk::PANE_W)
            .size_range(tk::PANE_RANGE)
            .frame(
                egui::Frame::new()
                    .fill(ui.visuals().panel_fill)
                    .inner_margin(egui::Margin {
                        top: 10,
                        ..tk::margin_pane()
                    }),
            )
            .show(ui, |ui| {
                let ui = &mut w11ui::chrome::contained(ui);
                let c = tk::colors(ui.visuals());
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), tk::CONTROL_H),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        if icons::button(
                            ui,
                            Icon::Close,
                            &format!("{} (Alt+P)", tr!("pane.close")),
                            false,
                        )
                        .clicked()
                        {
                            out.push(Action::ToggleSourcePane);
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.label(
                                RichText::new(tr!("pane.title"))
                                    .font(FontId::new(tk::TEXT_BODY, w11ui::style::bold()))
                                    .color(c.text_strong),
                            );
                        });
                    },
                );
                ui.add_space(tk::SPACE_8 - tk::SPACE_4);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        self.source_form(ui);
                    });
            });
    }

    fn source_form(&mut self, ui: &mut Ui) {
        use crate::feed::CATEGORIES;
        use crate::settings::{INTERVALS, RESOLUTIONS};
        let s = &mut self.settings;
        field(ui, &tr!("set.mode"), |ui| {
            combo(ui, "mode", menu::mode_name(s.mode), |ui| {
                for m in Mode::ALL {
                    w11ui::check::option_value(ui, &mut s.mode, m, menu::mode_name(m));
                }
            });
        });
        match s.mode {
            Mode::Category => field(ui, &tr!("set.category"), |ui| {
                combo(ui, "category", menu::cat_name(&s.category), |ui| {
                    for c in CATEGORIES {
                        w11ui::check::option_value(
                            ui,
                            &mut s.category,
                            c.to_string(),
                            menu::cat_name(c),
                        );
                    }
                });
            }),
            Mode::Favorites => {
                let user = &mut self.user_edit;
                let mut done = false;
                field(ui, &tr!("set.user"), |ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(user)
                            .hint_text(tr!("user.hint"))
                            .desired_width(f32::INFINITY),
                    );
                    done = r.lost_focus();
                });
                if done && s.user != user.trim() {
                    s.user = user.trim().to_string();
                }
            }
            _ => {}
        }
        let auto = tr!("set.res_auto", res = self.screen.replace('x', " × "));
        field(ui, &tr!("set.resolution"), |ui| {
            let cur = if feed::parse_resolution(&s.resolution).is_some() {
                s.resolution.replace('x', " × ")
            } else {
                auto.clone()
            };
            combo(ui, "resolution", cur, |ui| {
                w11ui::check::option_value(ui, &mut s.resolution, "auto".to_string(), auto.clone());
                for r in RESOLUTIONS {
                    w11ui::check::option_value(
                        ui,
                        &mut s.resolution,
                        r.to_string(),
                        r.replace('x', " × "),
                    );
                }
            });
        });
        // sections of a pane: 16
        ui.add_space(tk::SPACE_16 - tk::SPACE_8);
        switch(ui, &mut s.auto_change, &tr!("set.auto"));
        ui.add_space(tk::SPACE_4);
        ui.add_enabled_ui(s.auto_change, |ui| {
            field(ui, &tr!("set.interval"), |ui| {
                let mut list: Vec<u32> = INTERVALS.to_vec();
                if !list.contains(&s.interval_minutes) {
                    list.push(s.interval_minutes);
                    list.sort();
                }
                combo(
                    ui,
                    "interval",
                    menu::interval_name(s.interval_minutes),
                    |ui| {
                        for m in list {
                            w11ui::check::option_value(
                                ui,
                                &mut s.interval_minutes,
                                m,
                                menu::interval_name(m),
                            );
                        }
                    },
                );
            });
        });
    }

    fn info_bar(&mut self, ui: &mut Ui) {
        let c = tk::colors(ui.visuals());
        let (color, title, text, action) = if !self.service {
            (
                c.warning,
                tr!("info.no_service"),
                tr!("info.no_service_text"),
                Some((tr!("act.start"), true)),
            )
        } else {
            let Some(p) = self.state.problem.clone() else {
                return;
            };
            if self.state.busy != Busy::Idle {
                return;
            }
            let title = if matches!(p, crate::store::Problem::Desktop(_)) {
                tr!("info.desktop")
            } else if self.state.from_pool {
                tr!("info.from_pool")
            } else {
                tr!("info.problem")
            };
            (
                if p.is_warning() { c.warning } else { c.danger },
                title,
                p.describe(),
                Some((tr!("act.retry"), false)),
            )
        };
        tk::infobar_frame(ui.visuals(), color, true).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some((label, start)) = action
                        && ui.add(w11ui::button::standard(label)).clicked()
                    {
                        if start {
                            self.service = daemon::ensure();
                        } else {
                            self.next();
                        }
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                        icons::paint(ui.painter(), r, Icon::Info, color);
                        ui.label(
                            RichText::new(title)
                                .font(FontId::new(tk::TEXT_BODY, w11ui::style::bold()))
                                .color(c.text_primary),
                        );
                        ui.add(
                            egui::Label::new(RichText::new(text).color(c.text_primary)).truncate(),
                        );
                    });
                });
            });
        });
        ui.add_space(tk::SPACE_8);
    }

    fn empty(&mut self, ui: &mut Ui) {
        let c = tk::colors(ui.visuals());
        ui.vertical_centered(|ui| {
            ui.set_max_width(360.0);
            ui.add_space(40.0);
            let (r, _) = ui.allocate_exact_size(vec2(tk::ICON_XL, tk::ICON_XL), Sense::hover());
            icons::paint(ui.painter(), r, Icon::Pictures, c.text_secondary);
            ui.add_space(tk::SPACE_12 - tk::SPACE_4);
            ui.label(
                RichText::new(tr!("empty.title"))
                    .font(FontId::new(tk::TEXT_SUBTITLE, w11ui::style::bold()))
                    .color(c.text_strong),
            );
            ui.label(RichText::new(tr!("empty.text")).color(c.text_secondary));
            ui.add_space(tk::SPACE_16 - tk::SPACE_4);
            let busy = self.state.busy == Busy::Switching;
            if busy {
                ui.add(egui::Spinner::new().size(24.0));
            } else if ui.add(w11ui::button::accent(tr!("empty.action"))).clicked() {
                self.next();
            }
        });
    }

    fn preview(&mut self, ui: &mut Ui) {
        let c = tk::colors(ui.visuals());
        self.info_bar(ui);
        let Some(cur) = self.state.current.clone().filter(Pic::exists) else {
            self.empty(ui);
            return;
        };
        let next = self.state.next.clone().filter(Pic::exists);
        // below the picture: its name (2 lines), then the next picture (thumbnail 54 high)
        let below = 20.0 + 16.0 + tk::SPACE_16 + 54.0 + tk::SPACE_8;
        let avail = ui.available_size();
        let area = vec2(avail.x, (avail.y - below).max(80.0));
        // the picture's shape from its resolution (the texture may still be loading)
        let k = aspect(&cur);
        let shown = if area.x / area.y > k {
            vec2(area.y * k, area.y)
        } else {
            vec2(area.x, area.x / k)
        };
        // one column as wide as the picture, centred in the body: the name and the next picture
        // share its left edge (rule "Căn cột")
        let top = ui.cursor().min;
        let col = Rect::from_min_size(
            egui::pos2(top.x + ((avail.x - shown.x) / 2.0).round(), top.y),
            vec2(shown.x, avail.y),
        );
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(col)
                .layout(Layout::top_down(Align::Min)),
        );
        let ui = &mut child;
        let (r, _) = ui.allocate_exact_size(shown, Sense::hover());
        let (rr, resp) = (r, ui.interact(r, ui.scope_id().with("cur"), Sense::click()));
        egui::Image::new(uri(&cur))
            .corner_radius(CornerRadius::same(tk::RADIUS_MD as u8))
            .paint_at(ui, rr);
        ui.painter().rect_stroke(
            rr,
            tk::RADIUS_MD,
            Stroke::new(1.0, c.stroke_hairline),
            egui::StrokeKind::Inside,
        );
        if resp.on_hover_text(tr!("act.open_image")).double_clicked() {
            crate::desktop::open(&cur.path.to_string_lossy());
        }
        ui.add_space(tk::SPACE_8);
        ui.label(
            RichText::new(&cur.title)
                .font(FontId::new(tk::TEXT_BODY, w11ui::style::bold()))
                .color(c.text_strong),
        );
        let mut sub = vec![];
        if let Some(t) = self.state.set_at {
            sub.push(tr!("pic.set_at", time = clock(t)));
        }
        if cur.resolution.contains('x') {
            sub.push(cur.resolution.replace('x', " × "));
        }
        if self.state.from_pool {
            sub.push(tr!("pic.from_pool"));
        }
        ui.label(
            RichText::new(sub.join(" · "))
                .size(tk::TEXT_SMALL)
                .color(c.text_secondary),
        );
        ui.add_space(tk::SPACE_16 - tk::SPACE_4);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = tk::SPACE_12;
            // a fixed 16:9 frame, whatever the next picture's shape: the text beside it stays put
            // when the picture changes; the picture fills the frame, cropped at the centre
            const FRAME: f32 = 16.0 / 9.0;
            let (tr_, resp) = ui.allocate_exact_size(vec2(54.0 * FRAME, 54.0), Sense::click());
            match &next {
                Some(n) => {
                    let a = aspect(n);
                    let uv = if a > FRAME {
                        let w = FRAME / a;
                        Rect::from_min_max(
                            egui::pos2((1.0 - w) / 2.0, 0.0),
                            egui::pos2((1.0 + w) / 2.0, 1.0),
                        )
                    } else {
                        let h = a / FRAME;
                        Rect::from_min_max(
                            egui::pos2(0.0, (1.0 - h) / 2.0),
                            egui::pos2(1.0, (1.0 + h) / 2.0),
                        )
                    };
                    egui::Image::new(uri(n))
                        .uv(uv)
                        .corner_radius(CornerRadius::same(tk::RADIUS_SM as u8))
                        .paint_at(ui, tr_);
                    ui.painter().rect_stroke(
                        tr_,
                        tk::RADIUS_SM,
                        Stroke::new(1.0, c.stroke_hairline),
                        egui::StrokeKind::Inside,
                    );
                    if resp
                        .on_hover_text(format!("{} (F5)", tr!("act.next")))
                        .clicked()
                    {
                        self.next();
                    }
                }
                None => {
                    ui.painter().rect(
                        tr_,
                        tk::RADIUS_SM,
                        c.subtle_hover,
                        Stroke::new(1.0, c.stroke_hairline),
                        egui::StrokeKind::Inside,
                    );
                    if self.state.busy != Busy::Idle {
                        let s = Rect::from_center_size(tr_.center(), vec2(14.0, 14.0));
                        // painted, not added: `put` would take room in the row and push the text right
                        egui::Spinner::new().size(14.0).paint_at(ui, s);
                    }
                }
            }
            ui.vertical(|ui| {
                ui.add_space(tk::SPACE_8);
                ui.label(
                    RichText::new(tr!("pic.next"))
                        .size(tk::TEXT_SMALL)
                        .color(c.text_secondary),
                );
                let name = match (&next, self.state.busy) {
                    (Some(n), _) => n.title.clone(),
                    (None, Busy::Idle) => tr!("pic.next_none"),
                    (None, _) => tr!("status.prefetching"),
                };
                ui.add(egui::Label::new(RichText::new(name).color(c.text_primary)).truncate());
            });
        });
    }

    fn about_dialog(&mut self, ctx: &egui::Context) {
        if !self.about {
            return;
        }
        let open =
            w11ui::chrome::dialog_window(ctx, "about", &tr!("about.title"), [420.0, 300.0], |ui| {
                let c = tk::colors(ui.visuals());
                ui.vertical_centered(|ui| {
                    ui.add_space(tk::SPACE_8);
                    ui.add(
                        egui::Image::new(egui::include_image!("../assets/wslides.svg"))
                            .fit_to_exact_size(vec2(tk::ICON_HERO, tk::ICON_HERO)),
                    );
                    ui.add_space(tk::SPACE_8);
                    ui.label(
                        RichText::new(tr!("app.name"))
                            .font(FontId::new(tk::TEXT_DISPLAY, w11ui::style::bold()))
                            .color(c.text_strong),
                    );
                    ui.label(
                        RichText::new(tr!("about.version", v = env!("CARGO_PKG_VERSION")))
                            .color(c.text_secondary),
                    );
                    ui.add_space(tk::SPACE_8);
                    ui.label(tr!("about.desc"));
                    ui.add_space(tk::SPACE_4);
                    ui.hyperlink_to(
                        "github.com/xhkzeroone/wslides",
                        env!("CARGO_PKG_REPOSITORY"),
                    );
                    ui.label(
                        RichText::new(tr!("about.license"))
                            .size(tk::TEXT_SMALL)
                            .color(c.text_secondary),
                    );
                });
            });
        if !open {
            self.about = false;
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        w11ui::sysconf::poll(&ctx);
        if let Some(m) = &mut self.menu {
            m.attach(frame);
            self.pending.extend(m.poll());
        }
        if let Some(inst) = &mut self.instance {
            inst.set_focused(ctx.input(|i| i.focused));
            if !inst.poll().is_empty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        }
        self.poll();
        if !self.about {
            self.shortcuts(&ctx);
        }
        for a in std::mem::take(&mut self.pending) {
            self.run(&ctx, a);
        }
        ctx.request_repaint_after(Duration::from_millis(500));

        let menus = menu::build(&self.settings, self.state.current.is_some());
        let mut out = vec![];
        // no tabs: the title of the window in the bar, the rest is the frame of every w11ui app
        w11ui::chrome::simple_title_bar(ui, "title", &tr!("app.name"));
        self.tool_bar(ui, &menus, &mut out);
        self.status_bar(ui);
        self.pane(ui, &mut out);
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(ui.visuals().panel_fill)
                    .inner_margin(tk::margin_pane()),
            )
            .show(ui, |ui| self.preview(ui));
        self.about_dialog(&ctx);
        self.pending.extend(out);
        self.commit();
        if let Some(m) = &mut self.menu {
            m.set(menu::global(&menu::build(
                &self.settings,
                self.state.current.is_some(),
            )));
        }
        w11ui::chrome::window_frame(ui);
    }
}
