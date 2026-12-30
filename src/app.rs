//! The window: the wallpaper on the desktop and the next one on the left, the settings in the
//! pane on the right. Every change applies at once (no Save button): the settings are written
//! and the background service is told to read them again.

use std::time::{Duration, Instant, SystemTime};

use egui::{
    Align, Color32, CornerRadius, FontId, Key, Layout, Rect, RichText, Sense, Stroke, Ui, vec2,
};
use w11ui::icons::{self, Icon};
use w11ui::tokens as tk;

use crate::daemon::{self, Cmd};
use crate::feed::{self, CATEGORIES, Mode};
use crate::settings::{self, INTERVALS, Placement, RESOLUTIONS, Settings};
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
    /// The user name being typed (written when the field loses focus or on Enter).
    user_edit: String,
    about: bool,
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

fn mode_name(m: Mode) -> String {
    let key = format!("mode.{}", m.key());
    tr!(&key)
}

/// The category in the language of the window ("Black and White" → "Đen trắng").
fn cat_name(c: &str) -> String {
    let key = format!("cat.{}", feed::category_slug(c).unwrap_or_default());
    let t = tr!(&key);
    if t == key { c.to_string() } else { t }
}

fn fit_name(f: Placement) -> String {
    let key = format!("fit.{}", f.key());
    tr!(&key)
}

fn interval_name(min: u32) -> String {
    if min >= 1440 && min.is_multiple_of(1440) {
        tr!("interval.days", n = min / 1440)
    } else if min >= 60 && min.is_multiple_of(60) {
        tr!("interval.hours", n = min / 60)
    } else {
        tr!("interval.minutes", n = min)
    }
}

/// Width / height of the picture (16:9 when the name does not say).
fn aspect(p: &Pic) -> f32 {
    feed::parse_resolution(&p.resolution).map_or(16.0 / 9.0, |(w, h)| w as f32 / h as f32)
}

fn uri(p: &Pic) -> String {
    format!("file://{}", p.path.display())
}

/// The title bar of the w11ui apps with one tab, the app's own, drawn as `w11ui::tabs::tab_strip`
/// draws the active tab (34 high, 6 from the top, corners 8, feet that join the window's body,
/// icon 16 centred 18 from the left, 8, the name), without × and + (there is one page only).
fn title_bar(ui: &mut Ui) {
    w11ui::chrome::title_bar(ui, "title", |ui| {
        let w = (ui.available_width() - w11ui::chrome::controls_width() - 48.0)
            .clamp(tk::TAB_W_MIN, tk::TAB_W_MAX);
        let (full, resp) = ui.allocate_exact_size(vec2(w, tk::TITLEBAR_H), Sense::click_and_drag());
        // the tab moves the window like the rest of the bar
        if resp.double_clicked() {
            w11ui::chrome::toggle_maximize(ui.ctx());
        } else if resp.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        } else if resp.secondary_clicked() {
            w11ui::chrome::show_window_menu();
        }
        let rect = Rect::from_min_max(egui::pos2(full.min.x, full.max.y - tk::TAB_H), full.max);
        let fill = ui.visuals().panel_fill;
        let r = tk::RADIUS_LG as u8;
        let p = ui.painter();
        p.rect_filled(
            rect,
            CornerRadius {
                nw: r,
                ne: r,
                sw: 0,
                se: 0,
            },
            fill,
        );
        paint_feet(p, rect, fill);
        let ir = Rect::from_center_size(
            egui::pos2(rect.min.x + 18.0, rect.center().y),
            vec2(tk::ICON_MD, tk::ICON_MD),
        );
        let c = tk::colors(ui.visuals());
        icons::paint_color(
            p,
            ir,
            Icon::Pictures,
            c.text_primary,
            ui.visuals().dark_mode,
        );
        let focused = ui.ctx().input(|i| i.viewport().focused.unwrap_or(true));
        let col = if focused {
            c.text_strong
        } else {
            c.text_secondary
        };
        let text = Rect::from_min_max(
            egui::pos2(ir.max.x + tk::SPACE_8, rect.min.y),
            egui::pos2(rect.max.x - tk::SPACE_12, rect.max.y),
        );
        let g = p.layout_no_wrap(
            tr!("app.name"),
            egui::TextStyle::Body.resolve(ui.style()),
            col,
        );
        let y = rect.center().y - g.size().y / 2.0;
        p.with_clip_rect(text)
            .galley(egui::pos2(text.min.x, y), g, col);
    });
}

/// The rounded feet of the active tab (as `w11ui::tabs`): a quarter circle of radius 8 on each
/// side, joining the tab to the body below.
fn paint_feet(p: &egui::Painter, rect: Rect, fill: Color32) {
    const R: f32 = tk::RADIUS_LG;
    const N: usize = 10;
    let y = rect.max.y;
    for (x, dir) in [(rect.min.x, -1.0f32), (rect.max.x, 1.0f32)] {
        let c = egui::pos2(x + dir * R, y - R);
        let arc: Vec<egui::Pos2> = (0..=N)
            .map(|k| {
                let a = std::f32::consts::FRAC_PI_2 * k as f32 / N as f32;
                egui::pos2(c.x - dir * R * a.cos(), c.y + R * a.sin())
            })
            .collect();
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(egui::pos2(x, y), fill);
        for q in &arc {
            mesh.colored_vertex(*q, fill);
        }
        for k in 1..=N as u32 {
            mesh.add_triangle(0, k, k + 1);
        }
        p.add(egui::Shape::mesh(mesh));
        p.add(egui::Shape::line(arc, Stroke::new(1.0, fill)));
    }
}

/// Switch (design language, **Switch**): 40 × 20, knob 12, label 8 to the right; applies at once.
fn switch(ui: &mut Ui, on: &mut bool, label: &str) -> egui::Response {
    let c = tk::colors(ui.visuals());
    let font = FontId::proportional(tk::TEXT_BODY);
    let g = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, c.text_primary);
    let size = vec2(40.0 + tk::SPACE_8 + g.size().x, tk::CONTROL_H);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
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
                Color32::TRANSPARENT
            };
            let stroke = if enabled {
                c.stroke_field
            } else {
                c.text_disabled
            };
            p.rect(
                track,
                r,
                fill,
                Stroke::new(1.0, stroke),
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

/// A label above its field (4 apart), the field the full width of the pane.
fn field(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    let c = tk::colors(ui.visuals());
    ui.label(RichText::new(label).color(if ui.is_enabled() {
        c.text_primary
    } else {
        c.text_disabled
    }));
    add(ui);
    // rows of a form: 8 (item_spacing.y is 4)
    ui.add_space(tk::SPACE_4);
}

fn section(ui: &mut Ui, title: &str, first: bool) {
    if !first {
        // sections of a pane: 16
        ui.add_space(tk::SPACE_16 - tk::SPACE_8);
    }
    ui.label(
        RichText::new(title)
            .font(FontId::new(tk::TEXT_BODY, w11ui::style::bold()))
            .color(tk::colors(ui.visuals()).text_strong),
    );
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
        let (f5, f1, quit) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, Key::F5),
                i.consume_key(egui::Modifiers::NONE, Key::F1),
                i.consume_key(egui::Modifiers::COMMAND, Key::W)
                    || i.consume_key(egui::Modifiers::COMMAND, Key::Q),
            )
        });
        if f5 {
            self.next();
        }
        if f1 {
            self.about = true;
        }
        if quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn tool_bar(&mut self, ui: &mut Ui) {
        // toolbar 36, 12 at both ends (no sidebar); the right part first (rule "Khoảng cách" §5)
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
                        if icons::button(
                            ui,
                            Icon::Info,
                            &format!("{} (F1)", tr!("act.about")),
                            false,
                        )
                        .clicked()
                        {
                            self.about = true;
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = tk::SPACE_2;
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
                                self.next();
                            }
                            if icons::text_button(ui, Icon::Folder, &tr!("act.folder"), false)
                                .clicked()
                            {
                                crate::desktop::open(&crate::store::pool_dir().to_string_lossy());
                            }
                            let page = self.state.current.as_ref().map(|p| feed::page_url(&p.slug));
                            let r = ui
                                .add_enabled_ui(page.is_some(), |ui| {
                                    icons::text_button(ui, Icon::Link, &tr!("act.page"), false)
                                })
                                .inner;
                            if r.clicked()
                                && let Some(u) = page
                            {
                                crate::desktop::open(&u);
                            }
                        });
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

    fn pane(&mut self, ui: &mut Ui) {
        egui::Panel::right("settings")
            .resizable(true)
            .default_size(320.0)
            .size_range(tk::PANE_RANGE)
            .frame(
                egui::Frame::new()
                    .fill(ui.visuals().panel_fill)
                    .inner_margin(tk::margin_pane()),
            )
            .show(ui, |ui| {
                let ui = &mut w11ui::chrome::contained(ui);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        self.form(ui);
                    });
            });
    }

    fn form(&mut self, ui: &mut Ui) {
        let s = &mut self.settings;
        section(ui, &tr!("set.source"), true);
        field(ui, &tr!("set.mode"), |ui| {
            combo(ui, "mode", mode_name(s.mode), |ui| {
                for m in Mode::ALL {
                    w11ui::check::option_value(ui, &mut s.mode, m, mode_name(m));
                }
            });
        });
        match s.mode {
            Mode::Category => field(ui, &tr!("set.category"), |ui| {
                combo(ui, "category", cat_name(&s.category), |ui| {
                    for c in CATEGORIES {
                        w11ui::check::option_value(ui, &mut s.category, c.to_string(), cat_name(c));
                    }
                });
            }),
            Mode::Favorites => {
                let user = &mut self.user_edit;
                let mut commit = false;
                field(ui, &tr!("set.user"), |ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(user)
                            .hint_text(tr!("set.user_hint"))
                            .desired_width(f32::INFINITY),
                    );
                    commit = r.lost_focus();
                });
                if commit && s.user != *user {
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

        section(ui, &tr!("set.display"), false);
        field(ui, &tr!("set.fit"), |ui| {
            combo(ui, "fit", fit_name(s.fit), |ui| {
                for f in Placement::ALL {
                    w11ui::check::option_value(ui, &mut s.fit, f, fit_name(f));
                }
            });
        });
        switch(ui, &mut s.auto_change, &tr!("set.auto"));
        ui.add_space(tk::SPACE_4);
        ui.add_enabled_ui(s.auto_change, |ui| {
            field(ui, &tr!("set.interval"), |ui| {
                let mut list: Vec<u32> = INTERVALS.to_vec();
                if !list.contains(&s.interval_minutes) {
                    list.push(s.interval_minutes);
                    list.sort();
                }
                combo(ui, "interval", interval_name(s.interval_minutes), |ui| {
                    for m in list {
                        w11ui::check::option_value(
                            ui,
                            &mut s.interval_minutes,
                            m,
                            interval_name(m),
                        );
                    }
                });
            });
        });

        section(ui, &tr!("set.system"), false);
        switch(ui, &mut s.autostart, &tr!("set.autostart"));
        ui.add_space(tk::SPACE_4);
        field(ui, &tr!("set.language"), |ui| {
            let cur = w11ui::i18n::LANGUAGES
                .iter()
                .find(|(c, _)| *c == s.language)
                .map_or_else(|| tr!("set.lang_system"), |(_, n)| n.to_string());
            combo(ui, "lang", cur, |ui| {
                w11ui::check::option_value(
                    ui,
                    &mut s.language,
                    String::new(),
                    tr!("set.lang_system"),
                );
                for (c, n) in w11ui::i18n::LANGUAGES {
                    w11ui::check::option_value(ui, &mut s.language, c.to_string(), *n);
                }
            });
        });
        let c = tk::colors(ui.visuals());
        ui.add_space(tk::SPACE_4);
        ui.label(
            RichText::new(tr!("set.tray_hint"))
                .size(tk::TEXT_SMALL)
                .color(c.text_secondary),
        );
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
        let (rect, _) = ui.allocate_exact_size(area, Sense::hover());
        // the picture's shape from its resolution (the texture may still be loading)
        let k = aspect(&cur);
        let shown = if area.x / area.y > k {
            vec2(area.y * k, area.y)
        } else {
            vec2(area.x, area.x / k)
        };
        // left edge shared with the name and the next picture below (rule "Căn cột")
        let r = Rect::from_min_size(rect.min, shown);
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
            let (tr_, resp) = ui.allocate_exact_size(
                vec2(54.0 * next.as_ref().map_or(16.0 / 9.0, aspect), 54.0),
                Sense::click(),
            );
            match &next {
                Some(n) => {
                    egui::Image::new(uri(n))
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
                        ui.put(s, egui::Spinner::new().size(14.0));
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
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        w11ui::sysconf::poll(&ctx);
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
        ctx.request_repaint_after(Duration::from_millis(500));

        title_bar(ui);
        self.tool_bar(ui);
        self.status_bar(ui);
        self.pane(ui);
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(ui.visuals().panel_fill)
                    .inner_margin(tk::margin_pane()),
            )
            .show(ui, |ui| self.preview(ui));
        self.about_dialog(&ctx);
        self.commit();
        w11ui::chrome::window_frame(ui);
    }
}
