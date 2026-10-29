//! Screen layouts follow 1.20.4's `TitleScreen`, `JoinMultiplayerScreen`, `DirectJoinServerScreen`,
//! `EditServerScreen`, `ConfirmScreen`, `ConnectScreen`, `DisconnectedScreen`, `PauseScreen` and
//! `ChatScreen` (positions in GUI pixels relative to the scaled width/height).

use crate::servers::{PingState, ServerEntry};
use crate::widgets::{Button, TextField};
use crate::{App, Key, CHAT_FADE};
use mc_render::DrawList;
use std::time::Instant;

pub(crate) enum Screen {
    Title,
    Multiplayer {
        selected: Option<usize>,
        scroll: f32,
    },
    Direct {
        field: TextField,
    },
    Edit {
        index: Option<usize>,
        name: TextField,
        ip: TextField,
    },
    ConfirmDelete {
        index: usize,
    },
    Options {
        name: TextField,
    },
    Connecting {
        status: String,
    },
    Disconnected {
        title: String,
        reason: String,
    },
    Game,
    Pause,
    Chat {
        field: TextField,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Multiplayer,
    Options,
    Quit,
    Join,
    Direct,
    Add,
    Edit,
    Delete,
    Refresh,
    BackToTitle,
    DirectJoin,
    ToServerList,
    EditDone,
    DeleteYes,
    CancelConnect,
    OptionsDone,
    ReturnToGame,
    Disconnect,
    OpenChat,
    Pause,
    ToggleDebug,
    Noop,
}

const LIST_TOP: f32 = 32.0;
const ROW_H: f32 = 36.0;
const ROW_W: f32 = 305.0;

impl Screen {
    pub fn has_focused_field(&self) -> bool {
        match self {
            Screen::Direct { field } | Screen::Options { name: field } | Screen::Chat { field } => {
                field.focused
            }
            Screen::Edit { name, ip, .. } => name.focused || ip.focused,
            _ => false,
        }
    }

    fn fields(&mut self) -> Vec<&mut TextField> {
        match self {
            Screen::Direct { field } | Screen::Options { name: field } | Screen::Chat { field } => {
                vec![field]
            }
            Screen::Edit { name, ip, .. } => vec![name, ip],
            _ => Vec::new(),
        }
    }
}

impl App {
    fn buttons(&self) -> Vec<(Action, Button)> {
        let (w, h) = (self.gui_w, self.gui_h);
        let cx = (w / 2.0).floor();
        let t = |k: &str| self.tr(k);
        match &self.screen {
            Screen::Title => {
                let l = (h / 4.0).floor() + 48.0;
                vec![
                    // No integrated server or Realms in this client.
                    (
                        Action::Noop,
                        Button::new(cx - 100.0, l, 200.0, t("menu.singleplayer")).active(false),
                    ),
                    (
                        Action::Multiplayer,
                        Button::new(cx - 100.0, l + 24.0, 200.0, t("menu.multiplayer")),
                    ),
                    (
                        Action::Noop,
                        Button::new(cx - 100.0, l + 48.0, 200.0, t("menu.online")).active(false),
                    ),
                    (
                        Action::Options,
                        Button::new(cx - 100.0, l + 84.0, 98.0, t("menu.options")),
                    ),
                    (
                        Action::Quit,
                        Button::new(cx + 2.0, l + 84.0, 98.0, t("menu.quit"))
                            .active(self.cfg.allow_quit),
                    ),
                ]
            }
            Screen::Multiplayer { selected, .. } => {
                let sel = selected.is_some();
                vec![
                    (
                        Action::Join,
                        Button::new(cx - 154.0, h - 52.0, 100.0, t("selectServer.select"))
                            .active(sel),
                    ),
                    (
                        Action::Direct,
                        Button::new(cx - 50.0, h - 52.0, 100.0, t("selectServer.direct")),
                    ),
                    (
                        Action::Add,
                        Button::new(cx + 54.0, h - 52.0, 100.0, t("selectServer.add")),
                    ),
                    (
                        Action::Edit,
                        Button::new(cx - 154.0, h - 28.0, 70.0, t("selectServer.edit")).active(sel),
                    ),
                    (
                        Action::Delete,
                        Button::new(cx - 74.0, h - 28.0, 70.0, t("selectServer.delete"))
                            .active(sel),
                    ),
                    (
                        Action::Refresh,
                        Button::new(cx + 4.0, h - 28.0, 70.0, t("selectServer.refresh")),
                    ),
                    (
                        Action::BackToTitle,
                        Button::new(cx + 80.0, h - 28.0, 75.0, t("gui.back")),
                    ),
                ]
            }
            Screen::Direct { field } => {
                let y = (h / 4.0).floor();
                vec![
                    (
                        Action::DirectJoin,
                        Button::new(cx - 100.0, y + 108.0, 200.0, t("selectServer.select"))
                            .active(!field.value.trim().is_empty()),
                    ),
                    (
                        Action::ToServerList,
                        Button::new(cx - 100.0, y + 132.0, 200.0, t("gui.cancel")),
                    ),
                ]
            }
            Screen::Edit { name, ip, .. } => {
                let y = (h / 4.0).floor();
                let ok = !name.value.trim().is_empty() && !ip.value.trim().is_empty();
                vec![
                    (
                        Action::Noop,
                        Button::new(
                            cx - 100.0,
                            y + 72.0,
                            200.0,
                            format!(
                                "{}: {}",
                                t("addServer.resourcePack"),
                                t("addServer.resourcePack.prompt")
                            ),
                        )
                        .active(false),
                    ),
                    (
                        Action::EditDone,
                        Button::new(cx - 100.0, y + 114.0, 200.0, t("addServer.add")).active(ok),
                    ),
                    (
                        Action::ToServerList,
                        Button::new(cx - 100.0, y + 138.0, 200.0, t("gui.cancel")),
                    ),
                ]
            }
            Screen::ConfirmDelete { .. } => vec![
                (
                    Action::DeleteYes,
                    Button::new(
                        cx - 155.0,
                        (h / 6.0).floor() + 96.0,
                        150.0,
                        t("selectServer.deleteButton"),
                    ),
                ),
                (
                    Action::ToServerList,
                    Button::new(cx + 5.0, (h / 6.0).floor() + 96.0, 150.0, t("gui.cancel")),
                ),
            ],
            Screen::Options { name } => vec![(
                Action::OptionsDone,
                Button::new(cx - 100.0, (h / 6.0).floor() + 168.0, 200.0, t("gui.done"))
                    .active(mc_client::auth::validate_username(&name.value).is_ok()),
            )],
            Screen::Connecting { .. } => vec![(
                Action::CancelConnect,
                Button::new(
                    cx - 100.0,
                    (h / 4.0).floor() + 132.0,
                    200.0,
                    t("gui.cancel"),
                ),
            )],
            Screen::Disconnected { .. } => vec![(
                Action::ToServerList,
                Button::new(cx - 100.0, (h / 2.0).floor() + 40.0, 200.0, t("gui.toMenu")),
            )],
            Screen::Game => {
                if self.cfg.touch {
                    vec![
                        (Action::ToggleDebug, Button::new(w - 90.0, 4.0, 22.0, "F3")),
                        (Action::OpenChat, Button::new(w - 64.0, 4.0, 36.0, "Chat")),
                        (Action::Pause, Button::new(w - 24.0, 4.0, 20.0, "II")),
                    ]
                } else {
                    Vec::new()
                }
            }
            Screen::Pause => {
                let y = (h / 4.0).floor() + 8.0;
                vec![
                    (
                        Action::ReturnToGame,
                        Button::new(cx - 102.0, y, 204.0, t("menu.returnToGame")),
                    ),
                    (
                        Action::Noop,
                        Button::new(cx - 102.0, y + 24.0, 98.0, t("gui.advancements"))
                            .active(false),
                    ),
                    (
                        Action::Noop,
                        Button::new(cx + 4.0, y + 24.0, 98.0, t("gui.stats")).active(false),
                    ),
                    (
                        Action::Noop,
                        Button::new(cx - 102.0, y + 48.0, 98.0, t("menu.options")).active(false),
                    ),
                    (
                        Action::Noop,
                        Button::new(cx + 4.0, y + 48.0, 98.0, t("menu.shareToLan")).active(false),
                    ),
                    (
                        Action::Disconnect,
                        Button::new(cx - 102.0, y + 96.0, 204.0, t("menu.disconnect")),
                    ),
                ]
            }
            Screen::Chat { .. } => Vec::new(),
        }
    }

    /// Text field rectangles, in the same order as `Screen::fields`.
    fn field_rects(&self) -> Vec<(f32, f32, f32, f32)> {
        let (w, h) = (self.gui_w, self.gui_h);
        let cx = (w / 2.0).floor();
        match &self.screen {
            Screen::Direct { .. } => vec![(cx - 100.0, 116.0, 200.0, 20.0)],
            Screen::Edit { .. } => vec![
                (cx - 100.0, 66.0, 200.0, 20.0),
                (cx - 100.0, 106.0, 200.0, 20.0),
            ],
            Screen::Options { .. } => vec![(cx - 100.0, (h / 6.0).floor() + 40.0, 200.0, 20.0)],
            Screen::Chat { .. } => vec![(2.0, h - 14.0, w - 4.0, 12.0)],
            _ => Vec::new(),
        }
    }

    fn list_bottom(&self) -> f32 {
        self.gui_h - 64.0
    }

    fn row_left(&self) -> f32 {
        (self.gui_w / 2.0 - ROW_W / 2.0 + 2.0).floor()
    }

    fn act(&mut self, a: Action) {
        self.platform
            .log(mc_platform::Level::Info, &format!("action {a:?}"));
        let selected = match self.screen {
            Screen::Multiplayer { selected, .. } => selected,
            _ => None,
        };
        match a {
            Action::Noop => {}
            Action::Multiplayer | Action::ToServerList => self.open_server_list(),
            Action::Options => {
                self.screen = Screen::Options {
                    name: TextField::new(&self.username, 16).focused(),
                }
            }
            Action::Quit => self.request_quit(),
            Action::Join => {
                if let Some(ip) = selected
                    .and_then(|i| self.servers.get(i))
                    .map(|s| s.ip.clone())
                {
                    self.connect(&ip);
                }
            }
            Action::Direct => {
                self.screen = Screen::Direct {
                    field: TextField::new(&self.last_direct, 128).focused(),
                }
            }
            Action::Add => {
                self.screen = Screen::Edit {
                    index: None,
                    name: TextField::new(&self.tr("selectServer.defaultName"), 32).focused(),
                    ip: TextField::new("", 128),
                }
            }
            Action::Edit => {
                if let Some(i) = selected {
                    let s = self.servers[i].clone();
                    self.screen = Screen::Edit {
                        index: Some(i),
                        name: TextField::new(&s.name, 32).focused(),
                        ip: TextField::new(&s.ip, 128),
                    };
                }
            }
            Action::Delete => {
                if let Some(index) = selected {
                    self.screen = Screen::ConfirmDelete { index };
                }
            }
            Action::Refresh => self.open_server_list(),
            Action::BackToTitle => self.screen = Screen::Title,
            Action::DirectJoin => {
                if let Screen::Direct { field } = &self.screen {
                    let ip = field.value.trim().to_owned();
                    self.last_direct = ip.clone();
                    self.save_options();
                    self.connect(&ip);
                }
            }
            Action::EditDone => {
                if let Screen::Edit { index, name, ip } = &self.screen {
                    let entry = ServerEntry {
                        name: name.value.trim().to_owned(),
                        ip: ip.value.trim().to_owned(),
                    };
                    match index {
                        Some(i) => self.servers[*i] = entry,
                        None => self.servers.push(entry),
                    }
                    self.save_servers();
                    self.open_server_list();
                }
            }
            Action::DeleteYes => {
                if let Screen::ConfirmDelete { index } = self.screen {
                    if index < self.servers.len() {
                        self.servers.remove(index);
                        self.save_servers();
                    }
                }
                self.open_server_list();
            }
            Action::CancelConnect => {
                self.disconnect();
                self.open_server_list();
            }
            Action::OptionsDone => {
                if let Screen::Options { name } = &self.screen {
                    self.username = name.value.clone();
                    self.save_options();
                }
                self.screen = Screen::Title;
            }
            Action::ReturnToGame => self.screen = Screen::Game,
            Action::Disconnect => {
                self.disconnect();
                self.open_server_list();
            }
            Action::OpenChat => {
                self.screen = Screen::Chat {
                    field: TextField::new("", 256).focused(),
                }
            }
            Action::Pause => self.screen = Screen::Pause,
            Action::ToggleDebug => self.show_debug = !self.show_debug,
        }
    }

    fn open_server_list(&mut self) {
        self.screen = Screen::Multiplayer {
            selected: None,
            scroll: 0.0,
        };
        self.refresh_pings();
    }

    /// True if an active button is under the point (in game, other touches turn the camera).
    pub(crate) fn button_at(&self, mx: f32, my: f32) -> bool {
        self.buttons().iter().any(|(_, b)| b.clicked(mx, my))
    }

    pub(crate) fn click(&mut self, mx: f32, my: f32) {
        for (a, b) in self.buttons() {
            if b.clicked(mx, my) {
                self.act(a);
                return;
            }
        }
        // Focus whichever text field was hit.
        let rects = self.field_rects();
        if !rects.is_empty() {
            let hit: Vec<bool> = rects
                .iter()
                .map(|&(x, y, w, h)| mx >= x && my >= y && mx < x + w && my < y + h)
                .collect();
            if hit.iter().any(|&h| h) {
                for (f, h) in self.screen.fields().into_iter().zip(hit) {
                    f.focused = h;
                }
            }
        }
        // Server list rows.
        let (top, bottom, left) = (LIST_TOP, self.list_bottom(), self.row_left());
        let now = Instant::now();
        let count = self.servers.len();
        if let Screen::Multiplayer { selected, scroll } = &mut self.screen {
            if my >= top && my < bottom && mx >= left - 2.0 && mx < left + ROW_W - 2.0 {
                let idx = ((my - top - 4.0 + *scroll) / ROW_H).floor();
                if idx >= 0.0 && (idx as usize) < count {
                    let i = idx as usize;
                    let double = self
                        .last_click
                        .is_some_and(|(t, j)| j == i && now.duration_since(t).as_millis() < 250);
                    *selected = Some(i);
                    self.last_click = Some((now, i));
                    if double {
                        self.act(Action::Join);
                    }
                }
            }
        }
    }

    pub(crate) fn scroll(&mut self, lines: f32) {
        let max =
            (self.servers.len() as f32 * ROW_H + 8.0 - (self.list_bottom() - LIST_TOP)).max(0.0);
        if let Screen::Multiplayer { scroll, .. } = &mut self.screen {
            *scroll = (*scroll - lines * ROW_H / 2.0).clamp(0.0, max);
        }
    }

    pub(crate) fn text(&mut self, s: &str) {
        if let Some(f) = self.screen.fields().into_iter().find(|f| f.focused) {
            f.insert(s);
        }
    }

    pub(crate) fn key(&mut self, k: Key) {
        match (&mut self.screen, k) {
            (Screen::Game, Key::Escape) => self.screen = Screen::Pause,
            (Screen::Game, Key::Chat) => self.act(Action::OpenChat),
            (Screen::Game, Key::Enter) => self.act(Action::OpenChat),
            (Screen::Pause, Key::Escape) | (Screen::Chat { .. }, Key::Escape) => {
                self.screen = Screen::Game
            }
            (Screen::Chat { field }, Key::Enter) => {
                let msg = field.value.clone();
                self.screen = Screen::Game;
                self.send_chat(&msg);
            }
            (Screen::Title, Key::Escape) => {}
            (Screen::Multiplayer { .. } | Screen::Options { .. }, Key::Escape) => {
                self.screen = Screen::Title
            }
            (
                Screen::Direct { .. }
                | Screen::Edit { .. }
                | Screen::ConfirmDelete { .. }
                | Screen::Disconnected { .. },
                Key::Escape,
            ) => self.open_server_list(),
            (Screen::Connecting { .. }, Key::Escape) => self.act(Action::CancelConnect),
            (Screen::Direct { .. }, Key::Enter) => self.act(Action::DirectJoin),
            (Screen::Edit { name, ip, .. }, Key::Tab) => {
                let n = name.focused;
                name.focused = !n;
                ip.focused = n;
            }
            (Screen::Edit { name, ip, .. }, Key::Enter)
                if !name.value.trim().is_empty() && !ip.value.trim().is_empty() =>
            {
                self.act(Action::EditDone)
            }
            (Screen::Options { .. }, Key::Enter) => self.act(Action::OptionsDone),
            (Screen::Multiplayer { selected, .. }, Key::Up | Key::Down) => {
                let n = self.servers.len();
                if n > 0 {
                    let cur = selected.unwrap_or(0) as isize;
                    let next = if k == Key::Up { cur - 1 } else { cur + 1 };
                    *selected = Some(next.clamp(0, n as isize - 1) as usize);
                }
            }
            (
                Screen::Multiplayer {
                    selected: Some(_), ..
                },
                Key::Enter,
            ) => self.act(Action::Join),
            _ => {
                if let Some(f) = self.screen.fields().into_iter().find(|f| f.focused) {
                    f.key(k);
                }
            }
        }
    }

    // ---- Drawing ----

    pub(crate) fn draw(&self, d: &mut DrawList) {
        let g = &self.gfx;
        let (w, h) = (self.gui_w, self.gui_h);
        let cx = (w / 2.0).floor();
        let t = |k: &str| self.tr(k);
        let mouse = self.mouse;
        let time = self.time_ms();
        match &self.screen {
            Screen::Title => self.draw_title(d),
            Screen::Multiplayer { selected, scroll } => {
                self.draw_server_list(d, *selected, *scroll)
            }
            Screen::Direct { field } => {
                g.dirt(d, 0.0, 0.0, w, h, 64);
                g.text_centered(d, &t("selectServer.direct"), cx, 20.0, 0xFFFFFF);
                g.text(d, &t("addServer.enterIp"), cx - 99.0, 100.0, 0xA0A0A0);
                field.draw(g, d, cx - 100.0, 116.0, 200.0, 20.0, time);
            }
            Screen::Edit { name, ip, .. } => {
                g.dirt(d, 0.0, 0.0, w, h, 64);
                g.text_centered(d, &t("addServer.title"), cx, 17.0, 0xFFFFFF);
                g.text(d, &t("addServer.enterName"), cx - 99.0, 53.0, 0xA0A0A0);
                name.draw(g, d, cx - 100.0, 66.0, 200.0, 20.0, time);
                g.text(d, &t("addServer.enterIp"), cx - 99.0, 94.0, 0xA0A0A0);
                ip.draw(g, d, cx - 100.0, 106.0, 200.0, 20.0, time);
            }
            Screen::ConfirmDelete { index } => {
                g.dirt(d, 0.0, 0.0, w, h, 64);
                g.text_centered(d, &t("selectServer.deleteQuestion"), cx, 70.0, 0xFFFFFF);
                let name = self.servers.get(*index).map_or("", |s| s.name.as_str());
                g.text_centered(
                    d,
                    &self.lang.format("selectServer.deleteWarning", &[name]),
                    cx,
                    90.0,
                    0xFFFFFF,
                );
            }
            Screen::Options { name } => {
                g.dirt(d, 0.0, 0.0, w, h, 64);
                let y = (h / 6.0).floor();
                g.text_centered(d, &t("options.title"), cx, 15.0, 0xFFFFFF);
                g.text(d, "Username (offline mode)", cx - 99.0, y + 27.0, 0xA0A0A0);
                name.draw(g, d, cx - 100.0, y + 40.0, 200.0, 20.0, time);
                if let Err(e) = mc_client::auth::validate_username(&name.value) {
                    g.text_centered(d, &e, cx, y + 66.0, 0xFF5555);
                }
                for (i, line) in g.wrap("Servers must run with online-mode=false. Microsoft sign-in is not available in this build.", 300.0).iter().enumerate() {
                    g.text_centered(d, line, cx, y + 90.0 + i as f32 * 10.0, 0x808080);
                }
            }
            Screen::Connecting { status } => {
                g.dirt(d, 0.0, 0.0, w, h, 64);
                g.text_centered(d, status, cx, (h / 2.0).floor() - 50.0, 0xFFFFFF);
            }
            Screen::Disconnected { title, reason } => {
                g.dirt(d, 0.0, 0.0, w, h, 64);
                let lines = g.wrap(reason, w - 50.0);
                let total = 9.0 + 9.0 + lines.len() as f32 * 9.0;
                let mut y = ((h - total) / 2.0).floor() - 20.0;
                g.text_centered(d, title, cx, y, 0xAAAAAA);
                y += 18.0;
                for l in &lines {
                    g.text_centered(d, l, cx, y, 0xFFFFFF);
                    y += 9.0;
                }
            }
            Screen::Game | Screen::Pause | Screen::Chat { .. } => self.draw_game(d),
        }
        for (_, b) in self.buttons() {
            b.draw(g, d, mouse);
        }
        if self.cfg.touch {
            // Tiny diagnostics readout: frames advancing + taps arriving.
            let s = format!("f{} t{}", self.frames, self.taps);
            g.text_plain(
                d,
                &s,
                ((w - g.width(&s)) / 2.0).floor(),
                h - 9.0,
                0x80FFFFFF,
            );
        }
        if let Screen::Chat { field } = &self.screen {
            g.fill(d, 2.0, h - 14.0, w - 4.0, 12.0, 0x80000000);
            let mut f = field.clone();
            f.focused = true;
            // Chat input has no box sprite: draw text directly like ChatScreen.
            let shown = format!(
                "{}{}",
                f.value,
                if (time / 300) % 2 == 0 { "_" } else { "" }
            );
            g.text(d, &shown, 4.0, h - 12.0, 0xE0E0E0);
        }
    }

    fn draw_title(&self, d: &mut DrawList) {
        let g = &self.gfx;
        let (w, h) = (self.gui_w, self.gui_h);
        if self.has_panorama {
            // CubeMap.render: pitch sin(spin*0.001)*5+25, yaw -spin.
            d.set_panorama((self.spin * 0.001).sin() * 5.0 + 25.0, -self.spin);
            if let Some(o) = g.sprite("gui/title/background/panorama_overlay") {
                g.blit_region(d, o, 0.0, 0.0, w, h, 0.0, 0.0, o.w, o.h, 0xFFFFFFFF);
            }
        } else {
            g.dirt(d, 0.0, 0.0, w, h, 64);
        }
        // LogoRenderer: 256x44 logo at y=30, edition strip overlapping its bottom.
        let cx = (w / 2.0).floor();
        if let Some(logo) = g.sprite("gui/title/minecraft") {
            g.blit_region(
                d,
                logo,
                cx - 128.0,
                30.0,
                256.0,
                44.0,
                0.0,
                0.0,
                256.0,
                44.0,
                0xFFFFFFFF,
            );
        }
        if let Some(ed) = g.sprite("gui/title/edition") {
            g.blit_region(
                d,
                ed,
                cx - 64.0,
                30.0 + 44.0 - 7.0,
                128.0,
                14.0,
                0.0,
                0.0,
                128.0,
                14.0,
                0xFFFFFFFF,
            );
        }
        // SplashRenderer: rotated -20°, pulsing, yellow.
        if !self.splash.is_empty() {
            let ms = (self.time_ms() % 1000) as f32 / 1000.0;
            let mut s = 1.8 - (ms * std::f32::consts::TAU).sin().abs() * 0.1;
            s = s * 100.0 / (g.width(&self.splash) + 32.0);
            let (ox, oy) = (cx + 90.0, 70.0);
            let (sin, cos) = (-20f32).to_radians().sin_cos();
            let tw = g.width(&self.splash);
            let transform = move |p: [f32; 2]| {
                let (x, y) = (p[0] * s, p[1] * s);
                [ox + x * cos - y * sin, oy + x * sin + y * cos]
            };
            g.text_transformed(d, &self.splash, -tw / 2.0, -8.0, 0xFFFFFF00, &transform);
        }
        g.text(
            d,
            "mc-rs 0.1 (Minecraft 1.20.4 protocol)",
            2.0,
            h - 10.0,
            0xFFFFFF,
        );
    }

    fn draw_server_list(&self, d: &mut DrawList, selected: Option<usize>, scroll: f32) {
        let g = &self.gfx;
        let (w, h) = (self.gui_w, self.gui_h);
        let (top, bottom) = (LIST_TOP, self.list_bottom());
        // AbstractSelectionList: dark dirt inside, lighter dirt header/footer with shadows.
        g.dirt(d, 0.0, top, w, bottom - top, 32);
        let left = self.row_left();
        for (i, s) in self.servers.iter().enumerate() {
            let y = top + 4.0 + i as f32 * ROW_H - scroll;
            if y + ROW_H < top || y > bottom {
                continue;
            }
            if selected == Some(i) {
                g.fill(d, left - 2.0, y - 2.0, ROW_W, ROW_H, 0xFFFFFFFF);
                g.fill(d, left - 1.0, y - 1.0, ROW_W - 2.0, ROW_H - 2.0, 0xFF000000);
            }
            self.draw_server_row(d, i, s, left, y, ROW_W - 4.0);
        }
        g.dirt(d, 0.0, 0.0, w, top, 64);
        g.dirt(d, 0.0, bottom, w, h - bottom, 64);
        g.gradient(d, 0.0, top, w, 4.0, 0xFF000000, 0x00000000);
        g.gradient(d, 0.0, bottom - 4.0, w, 4.0, 0x00000000, 0xFF000000);
        g.text_centered(
            d,
            &self.tr("multiplayer.title"),
            (w / 2.0).floor(),
            20.0,
            0xFFFFFF,
        );
    }

    fn draw_server_row(
        &self,
        d: &mut DrawList,
        i: usize,
        s: &ServerEntry,
        x: f32,
        y: f32,
        width: f32,
    ) {
        let g = &self.gfx;
        let (state, icon) = self
            .pings
            .get(i)
            .map_or((&PingState::Pinging, None), |(st, ic)| (st, *ic));
        match icon.or_else(|| g.sprite("misc/unknown_server")) {
            Some(sp) => g.blit_sprite(d, sp, x, y, 32.0, 32.0),
            None => g.fill(d, x, y, 32.0, 32.0, 0xFF333333),
        }
        g.text(d, &s.name, x + 35.0, y + 1.0, 0xFFFFFF);
        let tick = (self.time_ms() / 100) as usize;
        let (motd, right, ping_sprite) = match state {
            PingState::Pinging => (
                self.tr("multiplayer.status.pinging"),
                String::new(),
                format!("pinging_{}", (tick % 8).min(4) + 1),
            ),
            PingState::Failed(_) => (
                format!("§4{}", self.tr("multiplayer.status.cannot_connect")),
                String::new(),
                "unreachable".into(),
            ),
            PingState::Done {
                motd,
                online,
                max,
                version,
                protocol,
                ping_ms,
            } => {
                if *protocol != mc_protocol::PROTOCOL_VERSION {
                    (motd.clone(), format!("§4{version}"), "incompatible".into())
                } else {
                    let bars = match ping_ms {
                        0..=149 => 5,
                        150..=299 => 4,
                        300..=599 => 3,
                        600..=999 => 2,
                        _ => 1,
                    };
                    (
                        motd.clone(),
                        format!("{online}§8/§7{max}"),
                        format!("ping_{bars}"),
                    )
                }
            }
        };
        for (n, line) in g.wrap(&motd, width - 32.0 - 2.0).iter().take(2).enumerate() {
            g.text(d, line, x + 35.0, y + 12.0 + n as f32 * 9.0, 0x808080);
        }
        g.blit(
            d,
            &format!("gui/sprites/server_list/{ping_sprite}"),
            x + width - 15.0,
            y,
            10.0,
            8.0,
        );
        if !right.is_empty() {
            g.text(
                d,
                &right,
                x + width - g.width(&right) - 17.0,
                y + 1.0,
                0x808080,
            );
        }
    }

    fn draw_game(&self, d: &mut DrawList) {
        let g = &self.gfx;
        let (w, h) = (self.gui_w, self.gui_h);
        if let Some(game) = &self.game {
            self.draw_screen_effects(d, game);
        }
        if let Some(c) = g.sprite("gui/sprites/hud/crosshair") {
            g.blit_sprite(
                d,
                c,
                ((w - c.w) / 2.0).floor(),
                ((h - c.h) / 2.0).floor(),
                c.w,
                c.h,
            );
        }
        if let Some(game) = &self.game {
            self.draw_hud(d, game);
            if self.cfg.touch && matches!(self.screen, Screen::Game) {
                self.draw_touch_controls(d);
            }
            if self.show_debug {
                self.draw_debug(d, game);
            }
            self.draw_chat(d, game, matches!(self.screen, Screen::Chat { .. }));
        }
        if matches!(self.screen, Screen::Pause) {
            g.gradient(d, 0.0, 0.0, w, h, 0xC0101010, 0xD0101010);
            g.text_centered(d, &self.tr("menu.game"), (w / 2.0).floor(), 40.0, 0xFFFFFF);
        }
    }

    /// What vanilla lays over the world before the HUD: the water overlay
    /// (`ScreenEffectRenderer.renderWater`) and the fancy-graphics vignette
    /// (`Gui.renderVignette`, without the world-border tint).
    fn draw_screen_effects(&self, d: &mut DrawList, game: &crate::Game) {
        let (w, h) = (self.gui_w, self.gui_h);
        let screen = [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]];
        if let (Some(p), Some(s)) = (&game.player, self.gfx.sprite("misc/underwater")) {
            if p.is_eye_in_water() && game.game_mode != 3 {
                let dim = game.dimension_render();
                let darken = crate::env::sky_darken_levels(
                    game.env.time_of_day(&dim),
                    game.env.rain_level(1.0),
                    game.env.thunder_level(1.0),
                );
                let eye = [p.pos[0], p.pos[1] + p.eye_height() as f64, p.pos[2]];
                let f =
                    (crate::env::local_brightness(&game.world, &dim, eye, darken) * 255.0) as u8;
                // The texture slides with the view: 4x4 repeats, offset by yaw and pitch / 64.
                let (m, n) = (-p.yaw / 64.0, p.pitch / 64.0);
                let uvs = [[4.0 + m, n], [m, n], [m, 4.0 + n], [4.0 + m, 4.0 + n]];
                d.quad(s.tex, screen, uvs, [f, f, f, 26]);
            }
        }
        if let Some(s) = self.gfx.sprite("misc/vignette") {
            let v = (game.env.vignette.clamp(0.0, 1.0) * 255.0) as u8;
            d.quad_multiply(
                s.tex,
                screen,
                [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                [v, v, v, 255],
            );
        }
    }

    /// Hotbar, hearts, food and the experience bar in vanilla's layout (`Gui.renderItemHotbar`,
    /// `renderPlayerHealth`). Spectators get none; creative players only the hotbar.
    fn draw_hud(&self, d: &mut DrawList, game: &crate::Game) {
        let g = &self.gfx;
        if game.game_mode == 3 {
            return;
        }
        let (w, h) = (self.gui_w, self.gui_h);
        let cx = (w / 2.0).floor();
        g.blit(
            d,
            "gui/sprites/hud/hotbar",
            cx - 91.0,
            h - 22.0,
            182.0,
            22.0,
        );
        g.blit(
            d,
            "gui/sprites/hud/hotbar_selection",
            cx - 91.0 - 1.0 + game.selected as f32 * 20.0,
            h - 23.0,
            24.0,
            23.0,
        );
        for (i, slot) in game.inventory[36..45].iter().enumerate() {
            let Some(stack) = slot else { continue };
            let (x, y) = (cx - 88.0 + i as f32 * 20.0, h - 19.0);
            if let Some(Some(icon)) = self.icons.get(&stack.item) {
                g.blit_sprite(d, *icon, x, y, 16.0, 16.0);
            }
            if stack.count > 1 {
                let s = stack.count.to_string();
                g.text(d, &s, x + 17.0 - g.width(&s), y + 9.0, 0xFFFFFF);
            }
        }
        if game.game_mode == 1 {
            return;
        }
        g.blit(
            d,
            "gui/sprites/hud/experience_bar_background",
            cx - 91.0,
            h - 29.0,
            182.0,
            5.0,
        );
        let y = h - 39.0;
        let health = game.health.ceil() as i32;
        for i in 0..10 {
            let x = cx - 91.0 + i as f32 * 8.0;
            g.blit(d, "gui/sprites/hud/heart/container", x, y, 9.0, 9.0);
            if i * 2 + 1 < health {
                g.blit(d, "gui/sprites/hud/heart/full", x, y, 9.0, 9.0);
            } else if i * 2 + 1 == health {
                g.blit(d, "gui/sprites/hud/heart/half", x, y, 9.0, 9.0);
            }
        }
        for i in 0..10 {
            let x = cx + 91.0 - i as f32 * 8.0 - 9.0;
            g.blit(d, "gui/sprites/hud/food_empty", x, y, 9.0, 9.0);
            if i * 2 + 1 < game.food {
                g.blit(d, "gui/sprites/hud/food_full", x, y, 9.0, 9.0);
            } else if i * 2 + 1 == game.food {
                g.blit(d, "gui/sprites/hud/food_half", x, y, 9.0, 9.0);
            }
        }
    }

    /// Joystick bottom-left, jump and sneak bottom-right (see `mc_input::Layout`).
    fn draw_touch_controls(&self, d: &mut DrawList) {
        let g = &self.gfx;
        let l = &self.touch.layout;
        let (cx, cy) = l.stick_center;
        let r = l.stick_radius;
        g.fill(d, cx - r, cy - r, 2.0 * r, 2.0 * r, 0x40000000);
        g.fill(d, cx - r, cy - r, 2.0 * r, 1.0, 0x60FFFFFF);
        g.fill(d, cx - r, cy + r - 1.0, 2.0 * r, 1.0, 0x60FFFFFF);
        g.fill(d, cx - r, cy - r, 1.0, 2.0 * r, 0x60FFFFFF);
        g.fill(d, cx + r - 1.0, cy - r, 1.0, 2.0 * r, 0x60FFFFFF);
        let (kx, ky) = self.touch.knob();
        let k = 9.0;
        let sprint = self.touch.movement().sprint;
        g.fill(
            d,
            cx + kx - k,
            cy + ky - k,
            2.0 * k,
            2.0 * k,
            if sprint { 0xB0FFD040 } else { 0xA0FFFFFF },
        );
        let button = |rect: mc_input::Rect, label: &str, on: bool, d: &mut DrawList| {
            g.fill(
                d,
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                if on { 0x90FFFFFF } else { 0x50000000 },
            );
            g.fill(d, rect.x, rect.y, rect.w, 1.0, 0x60FFFFFF);
            g.fill(d, rect.x, rect.y + rect.h - 1.0, rect.w, 1.0, 0x60FFFFFF);
            g.text_centered(
                d,
                label,
                rect.x + rect.w / 2.0,
                rect.y + (rect.h - 8.0) / 2.0,
                if on { 0x202020 } else { 0xFFFFFF },
            );
        };
        button(l.jump, "^", self.touch.jump_held(), d);
        button(l.sneak, "v", self.touch.sneak_on, d);
    }

    fn draw_debug(&self, d: &mut DrawList, game: &crate::Game) {
        let g = &self.gfx;
        // F3 style: grey boxes, no shadow.
        {
            let mut lines = vec![format!(
                "Minecraft 1.20.4 (mc-rs) {:.0} fps — {}",
                self.fps, game.address
            )];
            if let Some(p) = &game.player {
                let pos = p.pos;
                lines.push(format!(
                    "XYZ: {:.3} / {:.5} / {:.3}",
                    pos[0], pos[1], pos[2]
                ));
                let (bx, by, bz) = (
                    pos[0].floor() as i32,
                    pos[1].floor() as i32,
                    pos[2].floor() as i32,
                );
                lines.push(format!("Block: {bx} {by} {bz}"));
                lines.push(format!(
                    "Chunk: {} {} in {}",
                    bx >> 4,
                    bz >> 4,
                    game.dimension
                ));
                let below = (by - 3..by)
                    .rev()
                    .map(|y| game.world.block(bx, y, bz))
                    .find(|b| !b.is_air());
                if let Some(b) = below {
                    lines.push(format!("Standing on: {b}"));
                }
                lines.push(format!(
                    "Facing: yaw {:.1} pitch {:.1}",
                    p.yaw.rem_euclid(360.0),
                    p.pitch
                ));
                let v = p.vel;
                let state = [
                    (p.on_ground, "on ground"),
                    (p.sprinting, "sprinting"),
                    (p.is_crouching(), "sneaking"),
                    (p.abilities.flying, "flying"),
                    (p.is_in_water(), "in water"),
                ];
                let flags: Vec<&str> = state.iter().filter(|s| s.0).map(|s| s.1).collect();
                lines.push(format!(
                    "Motion: {:.3} {:.3} {:.3} {}",
                    v[0],
                    v[1],
                    v[2],
                    flags.join(", ")
                ));
                if let Some(t) = game.interact.target {
                    let b = game.world.block(t.pos[0], t.pos[1], t.pos[2]);
                    lines.push(format!(
                        "Targeted block: {} {} {} {:?} {b}",
                        t.pos[0], t.pos[1], t.pos[2], t.face
                    ));
                }
                if let Some((d, prog)) = game.interact.progress() {
                    lines.push(format!(
                        "Digging: {} {} {} {:.0}%",
                        d[0],
                        d[1],
                        d[2],
                        prog * 100.0
                    ));
                }
            }
            lines.push(format!(
                "Chunks loaded: {} ({:.1} MiB)",
                game.world.len(),
                game.world.heap_bytes() as f64 / 1048576.0
            ));
            let ws = &self.world_stats;
            lines.push(format!(
                "Sections: {} drawn / {} meshed, {}k quads, {:.1} / {:.1} MiB GPU",
                ws.drawn_sections,
                ws.sections,
                ws.drawn_quads / 1000,
                ws.gpu_bytes as f64 / 1048576.0,
                ws.gpu_capacity as f64 / 1048576.0
            ));
            let ms = &self.view.stats;
            let avg = ms.mesh_time.as_secs_f64() * 1000.0 / ms.meshed.max(1) as f64;
            lines.push(format!(
                "Meshing: {} in flight, {} chunks waiting, {avg:.2} ms/section",
                ms.in_flight, ms.pending_chunks
            ));
            for (i, l) in lines.iter().enumerate() {
                let y = 2.0 + i as f32 * 9.0;
                g.fill(d, 1.0, y - 1.0, g.width(l) + 1.0, 9.0, 0x90505050);
                g.text_plain(d, l, 2.0, y, 0xE0E0E0);
            }
        }
    }

    fn draw_chat(&self, d: &mut DrawList, game: &crate::Game, open: bool) {
        let g = &self.gfx;
        let h = self.gui_h;
        let width = 320f32.min(self.gui_w - 8.0);
        let mut y = h - 40.0;
        let now = Instant::now();
        let mut shown = 0;
        for (text, at) in game.chat.iter().rev() {
            let age = now.duration_since(*at);
            if !open && age > CHAT_FADE {
                break;
            }
            let fade = if open {
                1.0
            } else {
                (1.0 - age.as_secs_f32() / CHAT_FADE.as_secs_f32()).clamp(0.0, 1.0) * 10.0
            };
            let alpha = (fade.min(1.0) * 255.0) as u32;
            for line in g.wrap(text, width - 4.0).iter().rev() {
                g.fill(
                    d,
                    0.0,
                    y - 9.0,
                    width + 4.0,
                    9.0,
                    ((alpha / 2) << 24) & 0xFF000000,
                );
                g.text(d, line, 2.0, y - 8.0, (alpha.max(4) << 24) | 0xFFFFFF);
                y -= 9.0;
                shown += 1;
            }
            if shown >= if open { 20 } else { 10 } {
                break;
            }
        }
    }
}
