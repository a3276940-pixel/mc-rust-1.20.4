//! On-screen controls copied from PojavLauncher for iOS (Amethyst): its control layout files
//! (`controlmap/*.json`, every format version), its built-in default layout
//! (`generateAndSaveDefaultControl`), its joystick (`ControlJoystick`), its surface gestures
//! (`SurfaceViewController`) and its game controller mapping (`ControllerInput`). Like Pojav,
//! the controls only emulate a keyboard and mouse with GLFW key codes; the game reads those.
//!
//! Gestures on the free screen while playing: dragging turns the camera; a tap is a right
//! click (use / place); holding still for 0.4 s holds the left button (break / attack) until
//! the finger lifts. On the hotbar: a tap selects the slot, holding drops (Q), a double tap
//! on the same slot swaps hands (F). In menus the finger moves the cursor, a tap is a left
//! click, holding drags with the left button, and two fingers scroll. Holding two fingers
//! toggles the keyboard.
//!
//! Positions are in points (UIKit units); front-ends pass physical pixels and the screen's
//! pixels-per-point.

use mc_protocol::json::Json;

/// GLFW key codes the game understands (anything else is sent and ignored, as by vanilla).
pub mod glfw {
    pub const SPACE: i32 = 32;
    pub const SLASH: i32 = 47;
    pub const KEY_1: i32 = 49;
    pub const A: i32 = 65;
    pub const D: i32 = 68;
    pub const E: i32 = 69;
    pub const F: i32 = 70;
    pub const Q: i32 = 81;
    pub const S: i32 = 83;
    pub const T: i32 = 84;
    pub const W: i32 = 87;
    pub const ESCAPE: i32 = 256;
    pub const ENTER: i32 = 257;
    pub const TAB: i32 = 258;
    pub const BACKSPACE: i32 = 259;
    pub const F1: i32 = 290;
    pub const F2: i32 = 291;
    pub const F3: i32 = 292;
    pub const F5: i32 = 294;
    pub const LEFT_SHIFT: i32 = 340;
    pub const LEFT_CONTROL: i32 = 341;
}

/// Pojav's special key codes (`SPECIALBTN_*`).
pub const KEYBOARD: i32 = -1;
pub const TOGGLE_CONTROLS: i32 = -2;
pub const MOUSE_PRIMARY: i32 = -3;
pub const MOUSE_SECONDARY: i32 = -4;
pub const VIRTUAL_MOUSE: i32 = -5;
pub const MOUSE_MIDDLE: i32 = -6;
pub const SCROLL_UP: i32 = -7;
pub const SCROLL_DOWN: i32 = -8;
pub const MENU: i32 = -9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// What the controls did, in keyboard-and-mouse terms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Virtual {
    /// A GLFW key went down or up.
    Key {
        code: i32,
        down: bool,
    },
    Mouse {
        button: MouseButton,
        down: bool,
    },
    /// Camera motion while playing, in pixels (vanilla turns 0.15 degrees per pixel at the
    /// default sensitivity).
    Look {
        dx: f32,
        dy: f32,
    },
    /// The menu cursor moved to a point (physical pixels).
    Cursor {
        x: f32,
        y: f32,
    },
    /// Menu scroll, in GLFW scroll units (positive y scrolls up).
    Scroll {
        dy: f32,
    },
    /// Show or hide the on-screen keyboard.
    ToggleKeyboard,
    /// Pojav's "Runtime Menu" button.
    RuntimeMenu,
    /// A light (button, tap) or medium (long press) haptic tap.
    Haptic {
        medium: bool,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
}

/// One control as a layout file describes it (`ControlData`), before it is positioned.
#[derive(Clone, Debug)]
pub struct ControlData {
    pub name: String,
    pub keycodes: [i32; 4],
    pub dynamic_x: String,
    pub dynamic_y: String,
    pub width: f32,
    pub height: f32,
    pub opacity: f32,
    pub bg_color: u32,
    pub stroke_color: u32,
    pub stroke_width: f32,
    /// Percent of half the shorter side.
    pub corner_radius: f32,
    pub toggle: bool,
    pub swipeable: bool,
    pub pass_thru: bool,
    pub in_game: bool,
    pub in_menu: bool,
}

impl Default for ControlData {
    fn default() -> Self {
        ControlData {
            name: String::new(),
            keycodes: [0; 4],
            dynamic_x: "0".into(),
            dynamic_y: "0".into(),
            width: 50.0,
            height: 50.0,
            opacity: 1.0,
            bg_color: BUTTON_BG,
            stroke_color: 0xFFFF_FFFF,
            stroke_width: 0.0,
            corner_radius: 0.0,
            toggle: false,
            swipeable: false,
            pass_thru: false,
            in_game: true,
            in_menu: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
    Free,
    Right,
    Left,
    Up,
    Down,
}

#[derive(Clone, Debug)]
pub struct DrawerData {
    pub properties: ControlData,
    pub children: Vec<ControlData>,
    pub orientation: Orientation,
}

#[derive(Clone, Debug)]
pub struct JoystickData {
    pub data: ControlData,
    pub forward_lock: bool,
}

/// A control layout file (`controlmap/*.json`), normalised to version 8.
#[derive(Clone, Debug, Default)]
pub struct LayoutData {
    pub scaled_at: f32,
    pub buttons: Vec<ControlData>,
    pub drawers: Vec<DrawerData>,
    pub joysticks: Vec<JoystickData>,
}

/// Background of a default button.
pub const BUTTON_BG: u32 = 0x4D00_0000;
/// The system blue a toggle takes when on (at its background's alpha).
pub const TINT: u32 = 0x00_7AFF;

/// `control.press_duration`.
pub const PRESS_SECONDS: f64 = 0.4;
/// `control.button_scale`.
const BUTTON_SCALE: f32 = 100.0;
/// UILongPressGestureRecognizer's default for the two-finger keyboard gesture.
const TWO_FINGER_PRESS_SECONDS: f64 = 0.5;
/// UILongPressGestureRecognizer.allowableMovement.
const LONG_PRESS_SLOP: f32 = 10.0;
/// UITapGestureRecognizer's window for the second tap of a double tap.
const DOUBLE_TAP_SECONDS: f64 = 0.35;
/// Pojav releases a tapped mouse button after 33 ms.
const CLICK_SECONDS: f64 = 0.033;
/// `ControlJoystick` ignores the inner 35 % of its travel.
const DEAD_ZONE: f32 = 0.35;

fn num(j: &Json, key: &str) -> Option<f64> {
    j.get(key).and_then(Json::as_f64)
}

fn flag(j: &Json, key: &str) -> Option<bool> {
    match j.get(key)? {
        Json::Bool(b) => Some(*b),
        v => v.as_f64().map(|n| n != 0.0),
    }
}

fn text(j: &Json, key: &str) -> Option<String> {
    match j.get(key)? {
        Json::String(s) => Some(s.clone()),
        v => v.as_f64().map(|n| n.to_string()),
    }
}

/// ARGB colours are stored as signed or unsigned 32-bit numbers.
fn color(j: &Json, key: &str) -> Option<u32> {
    num(j, key).map(|n| n as i64 as u32)
}

impl ControlData {
    fn from_json(j: &Json) -> ControlData {
        let d = ControlData::default();
        let mut keycodes = [0; 4];
        if let Some(a) = j.get("keycodes").and_then(Json::as_array) {
            for (k, v) in keycodes.iter_mut().zip(a) {
                *k = v.as_f64().unwrap_or(0.0) as i32;
            }
        }
        ControlData {
            name: text(j, "name").unwrap_or_default(),
            keycodes,
            dynamic_x: text(j, "dynamicX").unwrap_or(d.dynamic_x),
            dynamic_y: text(j, "dynamicY").unwrap_or(d.dynamic_y),
            width: num(j, "width").unwrap_or(50.0) as f32,
            height: num(j, "height").unwrap_or(50.0) as f32,
            opacity: num(j, "opacity").unwrap_or(1.0) as f32,
            bg_color: color(j, "bgColor").unwrap_or(BUTTON_BG),
            stroke_color: color(j, "strokeColor").unwrap_or(0xFFFF_FFFF),
            stroke_width: num(j, "strokeWidth").unwrap_or(0.0) as f32,
            corner_radius: num(j, "cornerRadius").unwrap_or(0.0) as f32,
            toggle: flag(j, "isToggle").unwrap_or(false),
            swipeable: flag(j, "isSwipeable").unwrap_or(false),
            pass_thru: flag(j, "passThruEnabled").unwrap_or(false),
            in_game: flag(j, "displayInGame").unwrap_or(true),
            in_menu: flag(j, "displayInMenu").unwrap_or(true),
        }
    }
}

impl LayoutData {
    /// Parse a Pojav control layout, converting old versions like `convertLayoutIfNecessary`.
    /// `screen` is the screen size in points (version 2 stored absolute positions).
    pub fn parse(json: &str, screen: (f32, f32)) -> Result<LayoutData, String> {
        let j = Json::parse(json).map_err(|e| format!("not JSON: {e:?}"))?;
        if j.get("mGameMappingList").is_some() {
            return Err("this is a game controller mapping, not a touch layout".into());
        }
        let version = num(&j, "version").unwrap_or(0.0) as i32;
        if !(0..=8).contains(&version) {
            return Err(format!("unsupported layout version {version}"));
        }
        let scaled_at = num(&j, "scaledAt").unwrap_or(100.0) as f32;
        let list = |key: &str| j.get(key).and_then(Json::as_array).unwrap_or(&[]).to_vec();
        let mut buttons: Vec<ControlData> = Vec::new();
        for b in list("mControlDataList") {
            let mut c = ControlData::from_json(&b);
            if version <= 1 {
                // convertV1Layout: transparency, sizes in pixels at scaledAt, isRound, one
                // keycode plus held modifiers.
                c.bg_color = BUTTON_BG;
                c.stroke_width = 0.0;
                c.opacity = (100.0 - num(&b, "transparency").unwrap_or(0.0) as f32) / 100.0;
                c.width = c.width / scaled_at * 50.0;
                c.height = c.height / scaled_at * 50.0;
                if flag(&b, "isRound") == Some(true) {
                    c.corner_radius = 35.0;
                }
                let mut keys = vec![num(&b, "keycode").unwrap_or(0.0) as i32];
                for (k, code) in [
                    ("holdAlt", 342),
                    ("holdCtrl", glfw::LEFT_CONTROL),
                    ("holdShift", glfw::LEFT_SHIFT),
                ] {
                    if flag(&j, k) == Some(true) {
                        keys.push(code);
                    }
                }
                c.keycodes = [0; 4];
                for (dst, k) in c.keycodes.iter_mut().zip(keys) {
                    *dst = k;
                }
            }
            if version <= 2 && flag(&b, "isDynamicBtn") != Some(true) {
                // convertV2Layout: absolute pixels to fractions of the screen.
                let (x, y) = (num(&b, "x").unwrap_or(0.0), num(&b, "y").unwrap_or(0.0));
                c.dynamic_x = format!("{} * ${{screen_width}}", x as f32 / screen.0.max(1.0));
                c.dynamic_y = format!("{} * ${{screen_height}}", y as f32 / screen.1.max(1.0));
            }
            buttons.push(c);
        }
        let mut drawers = Vec::new();
        for d in list("mDrawerDataList") {
            let props = d
                .get("properties")
                .map(ControlData::from_json)
                .unwrap_or_default();
            let children = d
                .get("buttonProperties")
                .and_then(Json::as_array)
                .unwrap_or(&[])
                .iter()
                .map(ControlData::from_json)
                .collect();
            let orientation = match text(&d, "orientation").as_deref() {
                Some("RIGHT") => Orientation::Right,
                Some("LEFT") => Orientation::Left,
                Some("UP") => Orientation::Up,
                Some("DOWN") => Orientation::Down,
                _ => Orientation::Free,
            };
            drawers.push(DrawerData {
                properties: props,
                children,
                orientation,
            });
        }
        let mut joysticks = Vec::new();
        for s in list("mJoystickDataList") {
            let mut data = ControlData::from_json(&s);
            if version <= 7 && data.height > data.width {
                // convertV6_7Layout: joysticks become square, keeping height-based positions.
                let ratio = data.height / data.width;
                let r = format!("({ratio} * ${{height}})");
                data.dynamic_x = data.dynamic_x.replace("${height}", &r);
                data.dynamic_y = data.dynamic_y.replace("${height}", &r);
                data.height = data.width;
            }
            joysticks.push(JoystickData {
                data,
                forward_lock: flag(&s, "forwardLock").unwrap_or(false),
            });
        }
        if version <= 5 {
            // convertV3_4Layout: stroke width from percent, every control shown everywhere.
            for c in buttons
                .iter_mut()
                .chain(drawers.iter_mut().map(|d| &mut d.properties))
            {
                if version >= 3 {
                    c.stroke_width =
                        (c.width.max(c.height) / 2.0 * (c.stroke_width / 100.0)).trunc();
                }
                c.in_game = true;
                c.in_menu = true;
            }
        }
        Ok(LayoutData {
            scaled_at,
            buttons,
            drawers,
            joysticks,
        })
    }

    /// The built-in default layout (`generateAndSaveDefaultControl`), with its exact formulas.
    pub fn default_layout() -> LayoutData {
        #[allow(clippy::too_many_arguments)]
        fn b(
            name: &str,
            key: i32,
            x: &str,
            y: &str,
            w: f32,
            h: f32,
            toggle: bool,
            swipeable: bool,
            in_game: bool,
            in_menu: bool,
            stroke: f32,
        ) -> ControlData {
            ControlData {
                name: name.into(),
                keycodes: [key, 0, 0, 0],
                dynamic_x: x.into(),
                dynamic_y: y.into(),
                width: w,
                height: h,
                corner_radius: 100.0,
                toggle,
                swipeable,
                in_game,
                in_menu,
                stroke_width: stroke,
                ..ControlData::default()
            }
        }
        // px(69.6) / 100 * scale and friends, as Amethyst writes them.
        let s = |v: &str| format!("(px({v}) / 100.0 * ${{preferred_scale}})");
        let (b6, b4, h4, w9) = (s("69.6"), s("104.8"), s("40.0"), s("96.0"));
        let m = "${margin}";
        let right_col = format!(
            "0.94878495 * ${{screen_width}} - {b6} - {b6} - {m} + {b6} + {m} - {b6} - {m} + {b6} + {m}"
        );
        let top_row = format!(
            "1.0 * ${{screen_width}} - {b6} - {b4} - {m} + {b4} + {m} - {b4} - {m} + {b4} + {m}"
        );
        let menu_x = format!("{top_row} - {b4} - {m} - {b4} - {m} + {b4} + {m}");
        let jump_x = format!("{right_col} - {b6} - {m} + {b6} + {m}");
        let jump_y =
            "0.31131014 * ${screen_height} + (px(69.6) /100.0 * ${preferred_scale}) + ${margin}";
        let buttons = vec![
            b(
                "Jump",
                glfw::SPACE,
                &jump_x,
                jump_y,
                69.6,
                69.6,
                false,
                false,
                true,
                false,
                0.0,
            ),
            b(
                "Runtime\nMenu",
                MENU,
                &menu_x,
                "0.0 * ${screen_height}",
                104.8,
                39.2,
                false,
                false,
                true,
                true,
                0.0,
            ),
            b(
                "Shift",
                glfw::LEFT_SHIFT,
                &jump_x,
                "0.31131014 * ${screen_height}",
                69.6,
                69.6,
                true,
                false,
                true,
                true,
                0.0,
            ),
            b(
                "Right\nClick",
                MOUSE_SECONDARY,
                "0.8756154 * ${screen_width} - ${width}",
                "0.8178498 * ${screen_height} - ${height}",
                69.6,
                69.6,
                false,
                true,
                true,
                true,
                0.0,
            ),
            b(
                "Left\nClick",
                MOUSE_PRIMARY,
                "0.7756397 * ${screen_width} - ${width}",
                "0.8224885 * ${screen_height} - ${height}",
                69.6,
                69.6,
                false,
                true,
                true,
                true,
                0.0,
            ),
            b(
                "Middle\nClick",
                MOUSE_MIDDLE,
                "0.83548373 * ${screen_width} - ${width}",
                "0.67798775 * ${screen_height} - ${height}",
                69.6,
                69.6,
                false,
                true,
                true,
                true,
                0.0,
            ),
            b(
                "Sprint",
                glfw::LEFT_CONTROL,
                &format!("{right_col} - ${{width}} - {m}"),
                "0.31131014 * ${screen_height}",
                69.6,
                69.6,
                true,
                false,
                true,
                false,
                0.0,
            ),
            b(
                "Hide\nGUI",
                TOGGLE_CONTROLS,
                &format!("{top_row} - {b4} - {m} + {b4} + {m}"),
                "0.0 * ${screen_height}",
                69.6,
                40.0,
                false,
                false,
                true,
                true,
                0.0,
            ),
            b(
                "Pause",
                glfw::ESCAPE,
                &format!("{menu_x} - ${{width}} - {m}"),
                "0.0 * ${screen_height}",
                104.8,
                39.2,
                false,
                false,
                true,
                false,
                0.0,
            ),
            b(
                "Inventory",
                glfw::E,
                &format!("{menu_x} - {b4} - {m} - ${{width}} - {m}"),
                "0.0 * ${screen_height}",
                100.0,
                40.0,
                false,
                false,
                true,
                false,
                0.0,
            ),
            b(
                "Exit\nMenu",
                glfw::ESCAPE,
                &format!("{menu_x} - ${{width}} - {m}"),
                "0.0 * ${screen_height}",
                104.8,
                39.2,
                false,
                false,
                false,
                true,
                0.0,
            ),
        ];
        let y0 = "0.0026855469 * ${screen_height}";
        let row2 = format!("{y0} + {h4} + {m}");
        let col = |n: usize| {
            let mut e = "0.0 * ${screen_width}".to_owned();
            for _ in 0..n {
                e += &format!(" + {w9} + {m}");
            }
            e
        };
        let child = |name: &str, key: i32, x: String, y: &str, toggle: bool| {
            b(name, key, &x, y, 96.0, 40.0, toggle, false, true, true, 0.0)
        };
        let drawer = DrawerData {
            properties: b(
                "More",
                0,
                "0.0 * ${screen_width}",
                "0.0 * ${screen_height}",
                96.0,
                40.0,
                false,
                false,
                true,
                true,
                1.5,
            ),
            children: vec![
                child("Third\nperson", glfw::F5, col(1), y0, false),
                child("Debug\nMenu", glfw::F3, col(3), y0, false),
                child("Mouse\nToggle", VIRTUAL_MOUSE, col(2), &row2, false),
                child("Chat", glfw::T, col(0), &row2, false),
                child("Keyboard", KEYBOARD, col(1), &row2, false),
                child("Player\nList", glfw::TAB, col(2), y0, true),
            ],
            orientation: Orientation::Free,
        };
        let stick = ControlData {
            name: "button".into(),
            dynamic_x: "0.02326631 * ${screen_width}".into(),
            dynamic_y: "0.9753418 * ${screen_height} - ${height}".into(),
            width: 204.8,
            height: 204.8,
            stroke_color: 0x4D00_0000,
            // displayInGame YES, displayInMenu NO.
            in_menu: false,
            ..ControlData::default()
        };
        LayoutData {
            scaled_at: 100.0,
            buttons,
            drawers: vec![drawer],
            joysticks: vec![JoystickData {
                data: stick,
                forward_lock: false,
            }],
        }
    }
}

/// `ControlButton.calculateDynamicPos`: substitute the variables (in pixels), evaluate the
/// arithmetic, return points.
pub fn dynamic_pos(expr: &str, screen: (f32, f32), size: (f32, f32), scale: f32) -> f32 {
    let (sw, sh) = (screen.0 * scale, screen.1 * scale);
    let vars = [
        ("top", 0.0),
        ("left", 0.0),
        ("right", sw - size.0 * scale),
        ("bottom", sh - size.1 * scale),
        ("width", size.0 * scale),
        ("height", size.1 * scale),
        ("screen_width", sw),
        ("screen_height", sh),
        ("margin", 2.0 * scale),
        ("preferred_scale", BUTTON_SCALE),
    ];
    let mut s = expr.to_owned();
    for (k, v) in vars {
        s = s.replace(&format!("${{{k}}}"), &format!("({v})"));
    }
    s = s
        .replace("dp(", &format!("(1.0 / {scale} * "))
        .replace("px(", &format!("({scale} * "));
    eval(&s).unwrap_or(0.0) / scale
}

/// Arithmetic with + - * / and parentheses (what NSExpression is given here).
fn eval(s: &str) -> Option<f32> {
    struct P<'a> {
        b: &'a [u8],
        i: usize,
    }
    impl P<'_> {
        fn peek(&mut self) -> Option<u8> {
            while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
            self.b.get(self.i).copied()
        }
        fn expr(&mut self) -> Option<f64> {
            let mut v = self.term()?;
            while let Some(c @ (b'+' | b'-')) = self.peek() {
                self.i += 1;
                let r = self.term()?;
                v = if c == b'+' { v + r } else { v - r };
            }
            Some(v)
        }
        fn term(&mut self) -> Option<f64> {
            let mut v = self.unary()?;
            while let Some(c @ (b'*' | b'/')) = self.peek() {
                self.i += 1;
                let r = self.unary()?;
                v = if c == b'*' { v * r } else { v / r };
            }
            Some(v)
        }
        fn unary(&mut self) -> Option<f64> {
            match self.peek()? {
                b'-' => {
                    self.i += 1;
                    Some(-self.unary()?)
                }
                b'+' => {
                    self.i += 1;
                    self.unary()
                }
                b'(' => {
                    self.i += 1;
                    let v = self.expr()?;
                    if self.peek()? != b')' {
                        return None;
                    }
                    self.i += 1;
                    Some(v)
                }
                _ => {
                    let start = self.i;
                    while self.i < self.b.len()
                        && (self.b[self.i].is_ascii_digit()
                            || matches!(self.b[self.i], b'.' | b'e' | b'E')
                            || (matches!(self.b[self.i], b'-' | b'+')
                                && self.i > start
                                && matches!(self.b[self.i - 1], b'e' | b'E')))
                    {
                        self.i += 1;
                    }
                    std::str::from_utf8(&self.b[start..self.i])
                        .ok()?
                        .parse()
                        .ok()
                }
            }
        }
    }
    let mut p = P {
        b: s.as_bytes(),
        i: 0,
    };
    let v = p.expr()?;
    p.peek().is_none().then_some(v as f32)
}

/// A positioned control.
#[derive(Clone, Debug)]
pub struct Button {
    pub data: ControlData,
    pub rect: Rect,
    /// A drawer's own button: tapping it shows or hides its children.
    pub drawer: bool,
    /// A drawer child: the drawer's index.
    pub parent: Option<usize>,
    /// Toggle buttons: currently on.
    pub on: bool,
    /// Currently held by a finger (drawn with a faded label, like a highlighted UIButton).
    pub held: bool,
    /// Drawers: children shown.
    pub open: bool,
}

impl Button {
    pub fn label(&self) -> &str {
        &self.data.name
    }

    /// Hide GUI leaves the buttons that bring it back (`canBeHidden`).
    fn can_hide(&self) -> bool {
        !self
            .data
            .keycodes
            .iter()
            .any(|&k| k == TOGGLE_CONTROLS || k == VIRTUAL_MOUSE)
    }

    /// Background, with a toggle that is on taking the tint at the background's alpha.
    pub fn background(&self) -> u32 {
        if self.data.toggle && self.on {
            (self.data.bg_color & 0xFF00_0000) | TINT
        } else {
            self.data.bg_color
        }
    }
}

#[derive(Clone, Debug)]
pub struct Joystick {
    pub data: ControlData,
    pub rect: Rect,
    pub forward_lock: bool,
    /// Thumb offset from the centre, in points.
    pub thumb: (f32, f32),
    /// The forward lock is engaged (thumb parked on the lock).
    pub locked: bool,
    touch: Option<u64>,
    direction: Option<u8>,
}

impl Joystick {
    /// The lock, a quarter of the joystick's size, centred on its top edge.
    pub fn lock_rect(&self) -> Rect {
        let s = self.rect.w.min(self.rect.h) / 4.0;
        Rect {
            x: self.rect.x + self.rect.w / 2.0 - s / 2.0,
            y: self.rect.y - s / 2.0,
            w: s,
            h: s,
        }
    }

    /// The lock shows while pointing straight ahead (or while engaged).
    pub fn lock_shown(&self) -> bool {
        self.forward_lock && (self.direction == Some(2) || self.locked)
    }
}

#[derive(Clone, Copy, Debug)]
struct Surface {
    id: u64,
    start: (f32, f32),
    last: (f32, f32),
    last_t: f64,
    t0: f64,
    /// `shouldTriggerClick`: still inside the 5-point box around the first contact.
    click: bool,
    /// Moved more than the long press allows before it began.
    long_failed: bool,
    long_began: bool,
    /// The hotbar slot under the finger when it went down.
    hotbar: Option<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct PojavControls {
    /// Screen size in points and pixels per point.
    pub w: f32,
    pub h: f32,
    pub ui_scale: f32,
    /// Minecraft's GUI scale, in pixels per GUI unit (for the hotbar).
    pub gui_scale: f32,
    pub layout: LayoutData,
    pub buttons: Vec<Button>,
    pub joysticks: Vec<Joystick>,
    /// Buttons held by fingers: (touch, button index).
    pressed: Vec<(u64, usize)>,
    /// "Hide GUI": everything but the buttons that undo it is hidden.
    pub hidden: bool,
    /// Menu cursor moves like a trackpad and is drawn.
    pub virtual_mouse: bool,
    /// Virtual mouse position in points.
    pub cursor: (f32, f32),
    /// Playing (cursor grabbed) rather than in a menu.
    grabbing: bool,
    primary: Option<Surface>,
    hotbar_touch: Option<Surface>,
    /// Other fingers on the free screen (for the two-finger gestures).
    others: Vec<(u64, (f32, f32), f64)>,
    two_finger_fired: bool,
    last_hotbar_tap: Option<(u8, f64)>,
    /// Pass-through buttons whose finger also acts on the screen.
    pass_thru: Vec<u64>,
    /// Timed releases (the 33 ms clicks).
    timers: Vec<(f64, Virtual)>,
    out: Vec<Virtual>,
    /// The layout changed and must be positioned again.
    dirty: bool,
}

impl PojavControls {
    pub fn new(layout: LayoutData) -> PojavControls {
        PojavControls {
            layout,
            dirty: true,
            ..Default::default()
        }
    }

    /// Use another layout (the user imported one).
    pub fn set_layout(&mut self, layout: LayoutData) {
        self.cancel_all();
        self.layout = layout;
        self.buttons.clear();
        self.dirty = true;
    }

    /// Position the controls for a screen of `px_w` x `px_h` pixels.
    pub fn set_screen(&mut self, px_w: f32, px_h: f32, ui_scale: f32, gui_scale: f32) {
        let ui_scale = ui_scale.max(0.5);
        let (w, h) = (px_w / ui_scale, px_h / ui_scale);
        self.gui_scale = gui_scale;
        if (w, h, ui_scale) == (self.w, self.h, self.ui_scale) && !self.dirty {
            return;
        }
        self.dirty = false;
        let toggles: Vec<bool> = self.buttons.iter().map(|b| b.on).collect();
        self.w = w;
        self.h = h;
        self.ui_scale = ui_scale;
        // preProcessProperties: sizes saved at another button scale are rescaled.
        let k = BUTTON_SCALE / self.layout.scaled_at.max(1.0);
        let place = |d: &ControlData| {
            let size = (d.width * k, d.height * k);
            Rect {
                x: dynamic_pos(&d.dynamic_x, (w, h), size, ui_scale),
                y: dynamic_pos(&d.dynamic_y, (w, h), size, ui_scale),
                w: size.0,
                h: size.1,
            }
        };
        let button = |data: &ControlData, rect| Button {
            data: data.clone(),
            rect,
            drawer: false,
            parent: None,
            on: false,
            held: false,
            open: false,
        };
        let mut buttons: Vec<Button> = Vec::new();
        for d in &self.layout.buttons {
            buttons.push(button(d, place(d)));
        }
        for dr in &self.layout.drawers {
            let di = buttons.len();
            let drect = place(&dr.properties);
            let mut db = button(&dr.properties, drect);
            db.drawer = true;
            buttons.push(db);
            for (n, c) in dr.children.iter().enumerate() {
                let step = (n + 1) as f32;
                let (dw, dh) = (drect.w, drect.h);
                // alignButtons / resizeButtons: other orientations line the children up at the
                // drawer's size, 2 points apart.
                let rect = match dr.orientation {
                    Orientation::Free => place(c),
                    Orientation::Right => Rect {
                        x: drect.x + (dw + 2.0) * step,
                        ..drect
                    },
                    Orientation::Left => Rect {
                        x: drect.x - (dw + 2.0) * step,
                        ..drect
                    },
                    Orientation::Up => Rect {
                        y: drect.y - (dh + 2.0) * step,
                        ..drect
                    },
                    Orientation::Down => Rect {
                        y: drect.y + (dh + 2.0) * step,
                        ..drect
                    },
                };
                let mut b = button(c, rect);
                b.parent = Some(di);
                buttons.push(b);
            }
        }
        for (b, on) in buttons.iter_mut().zip(toggles) {
            b.on = on;
        }
        self.buttons = buttons;
        self.joysticks = self
            .layout
            .joysticks
            .iter()
            .map(|j| Joystick {
                data: j.data.clone(),
                rect: place(&j.data),
                forward_lock: j.forward_lock,
                thumb: (0.0, 0.0),
                locked: false,
                touch: None,
                direction: None,
            })
            .collect();
        if self.cursor == (0.0, 0.0) {
            self.cursor = (w / 2.0, h / 2.0);
        }
    }

    /// Switch between playing and menus (`isGrabbing`).
    pub fn set_grabbing(&mut self, grabbing: bool) {
        if grabbing == self.grabbing {
            return;
        }
        self.grabbing = grabbing;
        // Buttons that don't exist on the other side are let go.
        let gone: Vec<(u64, usize)> = self
            .pressed
            .iter()
            .copied()
            .filter(|&(_, i)| !self.visible(i))
            .collect();
        for (id, i) in gone {
            self.release_button(id, i, true);
        }
        for j in 0..self.joysticks.len() {
            if !self.joystick_visible(j) {
                self.release_stick(j);
            }
        }
        if grabbing {
            // updateGrabState: the virtual mouse goes back to the middle.
            self.cursor = (self.w / 2.0, self.h / 2.0);
        }
    }

    pub fn grabbing(&self) -> bool {
        self.grabbing
    }

    fn shown_here(&self, d: &ControlData) -> bool {
        if self.grabbing {
            d.in_game
        } else {
            d.in_menu
        }
    }

    /// Whether button `i` is drawn and takes touches right now.
    pub fn visible(&self, i: usize) -> bool {
        let b = &self.buttons[i];
        if self.hidden && b.can_hide() {
            return false;
        }
        if let Some(p) = b.parent {
            if !self.buttons[p].open {
                return false;
            }
        }
        self.shown_here(&b.data)
    }

    pub fn joystick_visible(&self, j: usize) -> bool {
        !self.hidden && self.shown_here(&self.joysticks[j].data)
    }

    fn to_pt(&self, x: f32, y: f32) -> (f32, f32) {
        (x / self.ui_scale, y / self.ui_scale)
    }

    /// `callback_SurfaceViewController_touchHotbar`: the slot under a point (pixels).
    fn hotbar_at(&self, px: f32, py: f32) -> Option<u8> {
        if !self.grabbing {
            return None;
        }
        let (sw, sh) = (self.w * self.ui_scale, self.h * self.ui_scale);
        let bar_h = (self.gui_scale * 20.0) as i32 as f32;
        if py < sh - bar_h {
            return None;
        }
        let bar_w = (self.gui_scale * 180.0) as i32 as f32;
        let bar_x = (sw as i32 / 2) as f32 - (bar_w as i32 / 2) as f32;
        if px < bar_x || px >= bar_x + bar_w {
            return None;
        }
        Some((((px - bar_x) / bar_w * 9.0) as u8).min(8))
    }

    fn emit(&mut self, v: Virtual) {
        self.out.push(v);
    }

    fn key(&mut self, code: i32, down: bool) {
        self.emit(Virtual::Key { code, down });
    }

    /// A finger went down at (x, y) pixels at time `t` seconds.
    pub fn down(&mut self, id: u64, x: f32, y: f32, t: f64) {
        let (px, py) = self.to_pt(x, y);
        // Topmost view first: joysticks were added last, then drawers, then buttons.
        if let Some(j) = (0..self.joysticks.len()).rev().find(|&j| {
            self.joystick_visible(j)
                && self.joysticks[j].touch.is_none()
                && self.joysticks[j].rect.contains(px, py)
        }) {
            self.joysticks[j].touch = Some(id);
            self.joysticks[j].locked = false;
            self.move_stick(j, px, py);
            return;
        }
        if let Some(i) = (0..self.buttons.len())
            .rev()
            .find(|&i| self.visible(i) && self.buttons[i].rect.contains(px, py))
        {
            self.press_button(id, i);
            if !self.buttons[i].data.pass_thru {
                return;
            }
            self.pass_thru.push(id);
        }
        let s = Surface {
            id,
            start: (px, py),
            last: (px, py),
            last_t: t,
            t0: t,
            click: true,
            long_failed: false,
            long_began: false,
            hotbar: self.hotbar_at(x, y),
        };
        if s.hotbar.is_some() {
            if self.hotbar_touch.is_none() {
                self.hotbar_touch = Some(s);
            }
        } else if self.primary.is_none() {
            self.primary = Some(s);
            if !self.grabbing {
                self.cursor_to(px, py, None);
            }
        } else {
            self.others.push((id, (px, py), t));
        }
    }

    pub fn moved(&mut self, id: u64, x: f32, y: f32, t: f64) {
        let (px, py) = self.to_pt(x, y);
        if let Some(j) = self.joysticks.iter().position(|j| j.touch == Some(id)) {
            self.move_stick(j, px, py);
            return;
        }
        if self.pressed.iter().any(|&(tid, _)| tid == id) {
            self.swipe(id, px, py);
            if !self.pass_thru.contains(&id) {
                return;
            }
        }
        if let Some(s) = self.hotbar_touch.as_mut().filter(|s| s.id == id) {
            track(s, px, py);
            return;
        }
        if let Some(mut s) = self.primary.filter(|s| s.id == id) {
            let (lx, ly) = s.last;
            track(&mut s, px, py);
            let dt = (t - s.last_t).max(1e-3);
            s.last_t = t;
            self.primary = Some(s);
            if self.grabbing {
                let k = self.ui_scale;
                self.emit(Virtual::Look {
                    dx: (px - lx) * k,
                    dy: (py - ly) * k,
                });
            } else {
                self.cursor_to(px, py, Some((px - lx, py - ly)));
                if !self.others.is_empty() {
                    // Two-finger pan: velocity over the view's height, per event.
                    let vy = (py - ly) as f64 / dt;
                    self.emit(Virtual::Scroll {
                        dy: (vy / self.h as f64) as f32,
                    });
                }
            }
            return;
        }
        if let Some(o) = self.others.iter_mut().find(|o| o.0 == id) {
            o.1 = (px, py);
        }
    }

    pub fn up(&mut self, id: u64, x: f32, y: f32, t: f64) {
        let (px, py) = self.to_pt(x, y);
        self.end(id, Some((px, py)), t);
    }

    /// The system took the touch.
    pub fn cancel(&mut self, id: u64, t: f64) {
        self.end(id, None, t);
    }

    fn end(&mut self, id: u64, at: Option<(f32, f32)>, t: f64) {
        if let Some(j) = self.joysticks.iter().position(|j| j.touch == Some(id)) {
            let s = &mut self.joysticks[j];
            s.touch = None;
            let on_lock = s.lock_shown() && at.is_some_and(|(x, y)| s.lock_rect().contains(x, y));
            if on_lock {
                // Released on the lock: keep walking forward.
                s.locked = true;
            } else {
                self.release_stick(j);
            }
            return;
        }
        if let Some(&(_, i)) = self.pressed.iter().find(|&&(tid, _)| tid == id) {
            let inside = at.is_some_and(|(x, y)| self.buttons[i].rect.contains(x, y));
            self.release_button(id, i, !inside);
            if !self.pass_thru.contains(&id) {
                return;
            }
            self.pass_thru.retain(|&p| p != id);
        }
        if let Some(s) = self.hotbar_touch.filter(|s| s.id == id) {
            self.hotbar_touch = None;
            let slot = s.hotbar.unwrap_or(0);
            if s.long_began {
                self.key(glfw::Q, false);
            } else if s.click && at.is_some() {
                self.emit(Virtual::Haptic { medium: false });
                self.key(glfw::KEY_1 + slot as i32, true);
                self.key(glfw::KEY_1 + slot as i32, false);
                match self.last_hotbar_tap {
                    Some((last, lt)) if last == slot && t - lt <= DOUBLE_TAP_SECONDS => {
                        self.key(glfw::F, true);
                        self.key(glfw::F, false);
                        self.last_hotbar_tap = None;
                    }
                    _ => self.last_hotbar_tap = Some((slot, t)),
                }
            }
            return;
        }
        if let Some(s) = self.primary.filter(|s| s.id == id) {
            self.primary = None;
            if s.long_began {
                self.emit(Virtual::Haptic { medium: true });
                self.emit(Virtual::Mouse {
                    button: MouseButton::Left,
                    down: false,
                });
            } else if s.click && at.is_some() && self.others.is_empty() && !self.two_finger_fired {
                // surfaceOnClick: right click while playing, left click in menus.
                let button = if self.grabbing {
                    MouseButton::Right
                } else {
                    MouseButton::Left
                };
                self.emit(Virtual::Haptic { medium: false });
                self.emit(Virtual::Mouse { button, down: true });
                self.timers.push((
                    t + CLICK_SECONDS,
                    Virtual::Mouse {
                        button,
                        down: false,
                    },
                ));
            }
            if self.others.is_empty() {
                self.two_finger_fired = false;
            }
            return;
        }
        self.others.retain(|o| o.0 != id);
        if self.others.is_empty() && self.primary.is_none() {
            self.two_finger_fired = false;
        }
    }

    /// Fire long presses and timed releases due by `t`.
    pub fn update(&mut self, t: f64) {
        if let Some(mut s) = self.hotbar_touch {
            if !s.long_began && !s.long_failed && t - s.t0 >= PRESS_SECONDS {
                s.long_began = true;
                s.click = false;
                self.hotbar_touch = Some(s);
                self.emit(Virtual::Haptic { medium: true });
                self.key(glfw::Q, true);
            }
        }
        if let Some(mut s) = self.primary {
            if !s.long_began
                && !s.long_failed
                && self.others.is_empty()
                && t - s.t0 >= PRESS_SECONDS
            {
                s.long_began = true;
                s.click = false;
                self.primary = Some(s);
                self.emit(Virtual::Haptic { medium: true });
                self.emit(Virtual::Mouse {
                    button: MouseButton::Left,
                    down: true,
                });
            }
            if !self.two_finger_fired
                && !s.long_began
                && self
                    .others
                    .first()
                    .is_some_and(|o| t - o.2.max(s.t0) >= TWO_FINGER_PRESS_SECONDS)
            {
                self.two_finger_fired = true;
                self.emit(Virtual::ToggleKeyboard);
            }
        }
        let mut due = Vec::new();
        self.timers.retain(|&(at, v)| {
            if at <= t {
                due.push(v);
                false
            } else {
                true
            }
        });
        self.out.extend(due);
    }

    /// Everything the controls did since the last call.
    pub fn take(&mut self) -> Vec<Virtual> {
        std::mem::take(&mut self.out)
    }

    /// Let go of everything (the app lost focus).
    pub fn cancel_all(&mut self) {
        for (id, i) in self.pressed.clone() {
            self.release_button(id, i, true);
        }
        for j in 0..self.joysticks.len() {
            self.release_stick(j);
        }
        if self.primary.is_some_and(|s| s.long_began) {
            self.emit(Virtual::Mouse {
                button: MouseButton::Left,
                down: false,
            });
        }
        if self.hotbar_touch.is_some_and(|s| s.long_began) {
            self.key(glfw::Q, false);
        }
        self.primary = None;
        self.hotbar_touch = None;
        self.others.clear();
        self.pass_thru.clear();
    }

    /// Move the menu cursor: to the finger, or by `delta` with the virtual mouse.
    fn cursor_to(&mut self, x: f32, y: f32, delta: Option<(f32, f32)>) {
        if self.virtual_mouse {
            if let Some((dx, dy)) = delta {
                self.cursor.0 = (self.cursor.0 + dx).clamp(0.0, self.w);
                self.cursor.1 = (self.cursor.1 + dy).clamp(0.0, self.h);
            }
        } else {
            self.cursor = (x, y);
        }
        let k = self.ui_scale;
        self.emit(Virtual::Cursor {
            x: self.cursor.0 * k,
            y: self.cursor.1 * k,
        });
    }

    /// Move the menu cursor by pixels (a game controller's stick).
    pub fn nudge_cursor(&mut self, dx: f32, dy: f32) {
        let k = self.ui_scale;
        self.cursor.0 = (self.cursor.0 + dx / k).clamp(0.0, self.w);
        self.cursor.1 = (self.cursor.1 + dy / k).clamp(0.0, self.h);
        self.emit(Virtual::Cursor {
            x: self.cursor.0 * k,
            y: self.cursor.1 * k,
        });
    }

    fn press_button(&mut self, id: u64, i: usize) {
        self.emit(Virtual::Haptic { medium: false });
        self.pressed.push((id, i));
        self.buttons[i].held = true;
        // Toggles act when lifted (executebtn_down skips buttons with a saved colour).
        if !self.buttons[i].data.toggle {
            self.act(i, true);
        }
    }

    /// `executebtn_up`: release, or flip a toggle when lifted inside it.
    fn release_button(&mut self, id: u64, i: usize, outside: bool) {
        self.pressed.retain(|&(tid, _)| tid != id);
        self.buttons[i].held = self.pressed.iter().any(|&(_, j)| j == i);
        if self.buttons[i].drawer {
            // ControlDrawer.touchesEnded: show or hide the children.
            self.buttons[i].open = !self.buttons[i].open;
            self.act(i, false);
            return;
        }
        if !self.buttons[i].data.toggle {
            self.act(i, false);
            return;
        }
        if outside {
            return;
        }
        let on = !self.buttons[i].on;
        self.buttons[i].on = on;
        self.act(i, on);
        self.emit(Virtual::Haptic { medium: false });
    }

    /// `executebtn_swipe`: sliding onto another swipeable button moves the press there.
    fn swipe(&mut self, id: u64, x: f32, y: f32) {
        let Some(&(_, cur)) = self.pressed.iter().find(|&&(tid, _)| tid == id) else {
            return;
        };
        if !self.buttons[cur].data.swipeable {
            return;
        }
        let next = (0..self.buttons.len()).find(|&j| {
            j != cur
                && self.buttons[j].data.swipeable
                && self.visible(j)
                && self.buttons[j].rect.contains(x, y)
        });
        if let Some(j) = next {
            self.release_button(id, cur, false);
            self.pressed.push((id, j));
            self.buttons[j].held = true;
            self.act(j, true);
        }
    }

    /// `executebtn`: every key code of the button, in order.
    fn act(&mut self, i: usize, down: bool) {
        for code in self.buttons[i].data.keycodes {
            match code {
                MOUSE_PRIMARY => self.emit(Virtual::Mouse {
                    button: MouseButton::Left,
                    down,
                }),
                MOUSE_SECONDARY => self.emit(Virtual::Mouse {
                    button: MouseButton::Right,
                    down,
                }),
                MOUSE_MIDDLE => self.emit(Virtual::Mouse {
                    button: MouseButton::Middle,
                    down,
                }),
                KEYBOARD if !down => self.emit(Virtual::ToggleKeyboard),
                TOGGLE_CONTROLS if !down => {
                    self.hidden = !self.hidden;
                    if self.hidden {
                        for j in 0..self.joysticks.len() {
                            self.release_stick(j);
                        }
                    }
                }
                VIRTUAL_MOUSE if !down && !self.grabbing => {
                    self.virtual_mouse = !self.virtual_mouse;
                }
                SCROLL_DOWN if !down => self.emit(Virtual::Scroll { dy: 1.0 }),
                SCROLL_UP if !down => self.emit(Virtual::Scroll { dy: -1.0 }),
                MENU if !down => self.emit(Virtual::RuntimeMenu),
                c if c > 0 => self.key(c, down),
                _ => {}
            }
        }
    }

    fn move_stick(&mut self, j: usize, x: f32, y: f32) {
        let s = &mut self.joysticks[j];
        let r = s.rect;
        let c = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let (mut dx, mut dy) = (x - c.0, y - c.1);
        let radius = dx.hypot(dy);
        let size = r.w.min(r.h);
        let max = size / 2.0 - size / 8.0;
        if radius > max {
            dx = dx * max / radius;
            dy = dy * max / radius;
        }
        s.thumb = (dx, dy);
        if radius >= max * DEAD_ZONE {
            // Normalised like callbackMoveX: thumb position over the frame, y up.
            let xv = (dx + r.w / 2.0) / r.w * 2.0 - 1.0;
            let yv = -(dy + r.h / 2.0) / r.h * 2.0 + 1.0;
            self.stick_direction(j, xv, yv);
        }
    }

    fn release_stick(&mut self, j: usize) {
        let s = &mut self.joysticks[j];
        s.touch = None;
        s.locked = false;
        s.thumb = (0.0, 0.0);
        if s.direction.is_some() {
            self.stick_direction(j, 0.0, 0.0);
        }
    }

    /// Eight directions from east counter-clockwise, each pressing W/A/S/D like Pojav.
    fn stick_direction(&mut self, j: usize, xv: f32, yv: f32) {
        let dir = direction(xv, yv);
        if dir == self.joysticks[j].direction {
            return;
        }
        self.joysticks[j].direction = dir;
        for (code, down) in wasd(dir) {
            self.key(code, down);
        }
    }
}

/// Pojav's eight-way direction of a stick (none when either axis is exactly 0).
fn direction(xv: f32, yv: f32) -> Option<u8> {
    (xv != 0.0 && yv != 0.0).then(|| {
        let deg = yv.atan2(xv).to_degrees().rem_euclid(360.0);
        ((deg + 22.5) / 45.0) as u8 % 8
    })
}

fn wasd(dir: Option<u8>) -> [(i32, bool); 4] {
    let d = dir.map_or(-1, |d| d as i32);
    [
        (glfw::W, (1..=3).contains(&d)),
        (glfw::A, (3..=5).contains(&d)),
        (glfw::S, (5..=7).contains(&d)),
        (glfw::D, d == 7 || d == 0 || d == 1),
    ]
}

fn track(s: &mut Surface, x: f32, y: f32) {
    s.last = (x, y);
    let (dx, dy) = (x - s.start.0, y - s.start.1);
    // clickRange: a 5-point box starting 2 points up and left of the contact.
    if !(-2.0..3.0).contains(&dx) || !(-2.0..3.0).contains(&dy) {
        s.click = false;
    }
    if !s.long_began && dx.hypot(dy) > LONG_PRESS_SLOP {
        s.long_failed = true;
    }
}

/// A game controller with Pojav's mapping file (`controlmap/gamepads/*.json`): buttons send
/// the mapped key, the left stick walks (WASD) or moves the menu cursor, the right stick
/// turns the camera.
#[derive(Clone, Debug, Default)]
pub struct Gamepad {
    /// (GLFW gamepad button, key code) while playing and in menus.
    game: Vec<(i32, i32)>,
    menu: Vec<(i32, i32)>,
    shift_toggled: bool,
    left_dir: Option<u8>,
    /// The stick value that moves the camera or cursor (`lastXValue`/`lastYValue`).
    stick: (f32, f32),
    last_t: Option<f64>,
}

/// GLFW gamepad button numbers (the triggers get Pojav's own 349/350).
pub mod pad {
    pub const A: i32 = 0;
    pub const B: i32 = 1;
    pub const X: i32 = 2;
    pub const Y: i32 = 3;
    pub const LEFT_BUMPER: i32 = 4;
    pub const RIGHT_BUMPER: i32 = 5;
    pub const BACK: i32 = 6;
    pub const START: i32 = 7;
    pub const GUIDE: i32 = 8;
    pub const LEFT_THUMB: i32 = 9;
    pub const RIGHT_THUMB: i32 = 10;
    pub const DPAD_UP: i32 = 11;
    pub const DPAD_RIGHT: i32 = 12;
    pub const DPAD_DOWN: i32 = 13;
    pub const DPAD_LEFT: i32 = 14;
    pub const LEFT_TRIGGER: i32 = 349;
    pub const RIGHT_TRIGGER: i32 = 350;
}

impl Gamepad {
    /// Pojav's default gamepad mapping.
    pub fn default_mapping() -> Gamepad {
        use pad::*;
        Gamepad {
            game: vec![
                (LEFT_BUMPER, SCROLL_UP),
                (RIGHT_BUMPER, SCROLL_DOWN),
                (LEFT_TRIGGER, MOUSE_SECONDARY),
                (RIGHT_TRIGGER, MOUSE_PRIMARY),
                (BACK, glfw::TAB),
                (START, glfw::ESCAPE),
                (A, glfw::SPACE),
                (B, glfw::Q),
                (X, glfw::E),
                (Y, glfw::F),
                (DPAD_UP, glfw::LEFT_SHIFT),
                (DPAD_DOWN, 79),
                (DPAD_LEFT, 74),
                (DPAD_RIGHT, 75),
                (LEFT_THUMB, glfw::LEFT_CONTROL),
                (RIGHT_THUMB, glfw::LEFT_SHIFT),
            ],
            menu: vec![
                (LEFT_BUMPER, SCROLL_UP),
                (RIGHT_BUMPER, SCROLL_DOWN),
                (A, MOUSE_PRIMARY),
                (B, glfw::ESCAPE),
                (X, MOUSE_SECONDARY),
                (Y, glfw::LEFT_SHIFT),
                (DPAD_DOWN, 79),
                (DPAD_LEFT, 74),
                (DPAD_RIGHT, 75),
            ],
            ..Default::default()
        }
    }

    pub fn parse(json: &str) -> Result<Gamepad, String> {
        let j = Json::parse(json).map_err(|e| format!("not JSON: {e:?}"))?;
        let list = |key: &str| -> Result<Vec<(i32, i32)>, String> {
            Ok(j.get(key)
                .and_then(Json::as_array)
                .ok_or_else(|| format!("no {key}"))?
                .iter()
                .filter_map(|m| Some((num(m, "gamepad_button")? as i32, num(m, "keycode")? as i32)))
                .collect())
        };
        Ok(Gamepad {
            game: list("mGameMappingList")?,
            menu: list("mMenuMappingList")?,
            ..Default::default()
        })
    }

    /// `ControllerInput.sendKeyEvent`.
    pub fn button(&mut self, c: &mut PojavControls, button: i32, pressed: bool) {
        let map = if c.grabbing { &self.game } else { &self.menu };
        let Some(&(_, code)) = map.iter().rev().find(|m| m.0 == button) else {
            return;
        };
        match code {
            0 | -1 => {}
            k if k == -glfw::LEFT_SHIFT => {
                if !pressed {
                    self.shift_toggled = !self.shift_toggled;
                    c.key(glfw::LEFT_SHIFT, self.shift_toggled);
                }
            }
            MOUSE_PRIMARY => c.emit(Virtual::Mouse {
                button: MouseButton::Left,
                down: pressed,
            }),
            MOUSE_SECONDARY => c.emit(Virtual::Mouse {
                button: MouseButton::Right,
                down: pressed,
            }),
            MOUSE_MIDDLE => c.emit(Virtual::Mouse {
                button: MouseButton::Middle,
                down: pressed,
            }),
            SCROLL_UP if pressed => c.emit(Virtual::Scroll { dy: 1.0 }),
            SCROLL_DOWN if pressed => c.emit(Virtual::Scroll { dy: -1.0 }),
            SCROLL_UP | SCROLL_DOWN => {}
            k => c.key(k, pressed),
        }
    }

    /// Left thumbstick (`valueChangedHandler`).
    pub fn left_stick(&mut self, c: &mut PojavControls, x: f32, y: f32) {
        if !c.grabbing {
            self.stick = (x, y);
            return;
        }
        let dir = direction(x, y);
        if dir == self.left_dir {
            return;
        }
        self.left_dir = dir;
        for (code, down) in wasd(dir) {
            c.key(code, down);
        }
    }

    pub fn right_stick(&mut self, c: &PojavControls, x: f32, y: f32) {
        if c.grabbing {
            self.stick = (x, y);
        }
    }

    /// `ControllerInput.tick`: the stick as mouse motion, 18 points per 60 Hz frame at full
    /// tilt, with a squared response.
    pub fn tick(&mut self, c: &mut PojavControls, t: f64) {
        let (x, y) = self.stick;
        if let Some(last) = self.last_t {
            if x != 0.0 || y != 0.0 {
                let accel = x.hypot(y).powi(2).min(1.0);
                let k = ((t - last) / (1.0 / 60.0)) as f32;
                let (dx, dy) = (x * accel * 18.0 * k, -y * accel * 18.0 * k);
                // sendTouchPoint: points times the screen scale.
                if c.grabbing {
                    c.emit(Virtual::Look {
                        dx: dx * c.ui_scale,
                        dy: dy * c.ui_scale,
                    });
                } else {
                    c.nudge_cursor(dx * c.ui_scale, dy * c.ui_scale);
                }
            }
        }
        self.last_t = Some(t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An 11-inch iPad in landscape: 1194 x 834 points at 2x.
    fn ipad() -> PojavControls {
        let mut c = PojavControls::new(LayoutData::default_layout());
        c.set_screen(2388.0, 1668.0, 2.0, 4.0);
        c.set_grabbing(true);
        c
    }

    fn center(r: Rect) -> (f32, f32) {
        ((r.x + r.w / 2.0) * 2.0, (r.y + r.h / 2.0) * 2.0)
    }

    fn find(c: &PojavControls, label: &str) -> usize {
        c.buttons.iter().position(|b| b.label() == label).unwrap()
    }

    fn key(code: i32, down: bool) -> Virtual {
        Virtual::Key { code, down }
    }

    fn mouse(button: MouseButton, down: bool) -> Virtual {
        Virtual::Mouse { button, down }
    }

    #[test]
    fn expressions_evaluate_like_nsexpression() {
        assert_eq!(eval("1 + 2 * 3"), Some(7.0));
        assert_eq!(eval("(1 + 2) * -3 / 2"), Some(-4.5));
        assert_eq!(eval("0.5  * (100)"), Some(50.0));
        let x = dynamic_pos("${right} - ${margin}", (1000.0, 800.0), (50.0, 50.0), 2.0);
        assert!((x - 948.0).abs() < 1e-3, "{x}");
        let y = dynamic_pos(
            "0.5 * ${screen_height} - (px(50.0) / 100.0 * ${preferred_scale})",
            (1000.0, 800.0),
            (50.0, 50.0),
            2.0,
        );
        assert!((y - 350.0).abs() < 1e-3, "{y}");
    }

    #[test]
    fn layout_matches_pojav_default() {
        let c = ipad();
        let jump = &c.buttons[find(&c, "Jump")];
        assert!(
            (jump.rect.x - (0.948_784_95 * 1194.0 - 69.6)).abs() < 1e-2,
            "{:?}",
            jump.rect
        );
        assert!((jump.rect.y - (0.311_310_14 * 834.0 + 71.6)).abs() < 1e-2);
        let hide = &c.buttons[find(&c, "Hide\nGUI")];
        assert!((hide.rect.x + hide.rect.w - 1194.0).abs() < 1e-2);
        // Top-right row: Inventory, Pause, Runtime Menu, Hide GUI, 2 points apart.
        let inv = c.buttons[find(&c, "Inventory")].rect;
        let pause = c.buttons[find(&c, "Pause")].rect;
        let menu = c.buttons[find(&c, "Runtime\nMenu")].rect;
        assert!(
            (inv.x + inv.w + 2.0 - pause.x).abs() < 1e-2,
            "{inv:?} {pause:?}"
        );
        assert!((pause.x + pause.w + 2.0 - menu.x).abs() < 1e-2);
        assert!((menu.x + menu.w + 2.0 - hide.rect.x).abs() < 1e-2);
        let j = c.joysticks[0].rect;
        assert!((j.y + j.h - 0.975_341_8 * 834.0).abs() < 1e-2);
        let third = c.buttons[find(&c, "Third\nperson")].rect;
        assert!((third.x - 98.0).abs() < 1e-2);
    }

    #[test]
    fn joystick_presses_wasd_in_eight_directions() {
        let mut c = ipad();
        let (cx, cy) = center(c.joysticks[0].rect);
        c.down(1, cx, cy, 0.0);
        assert!(c.take().is_empty(), "the centre is inside the dead zone");
        // Exactly vertical counts as no direction in Pojav (xValue == 0); fingers never are.
        c.moved(1, cx + 1.0, cy - 140.0, 0.1);
        let keys = c.take();
        assert!(keys.contains(&key(glfw::W, true)));
        assert!(keys.contains(&key(glfw::D, false)));
        c.moved(1, cx - 100.0, cy - 100.0, 0.2);
        let keys = c.take();
        assert!(keys.contains(&key(glfw::W, true)));
        assert!(keys.contains(&key(glfw::A, true)));
        // Back inside the dead zone: the last direction stays held.
        c.moved(1, cx - 5.0, cy - 5.0, 0.3);
        assert!(c.take().is_empty());
        c.up(1, cx, cy, 0.4);
        let keys = c.take();
        assert!(keys.contains(&key(glfw::W, false)));
        assert!(keys.contains(&key(glfw::A, false)));
    }

    #[test]
    fn tap_uses_and_hold_breaks() {
        let mut c = ipad();
        c.down(5, 1200.0, 600.0, 1.0);
        c.moved(5, 1201.0, 601.0, 1.05);
        c.up(5, 1201.0, 601.0, 1.1);
        c.update(1.1);
        assert!(c.take().contains(&mouse(MouseButton::Right, true)));
        c.update(1.2);
        assert!(c.take().contains(&mouse(MouseButton::Right, false)));
        c.down(6, 1200.0, 600.0, 2.0);
        c.update(2.3);
        assert!(c.take().iter().all(|v| !matches!(v, Virtual::Mouse { .. })));
        c.update(2.41);
        assert!(c.take().contains(&mouse(MouseButton::Left, true)));
        // Turning while holding keeps breaking.
        c.moved(6, 1300.0, 600.0, 2.5);
        assert!(c.take().contains(&Virtual::Look { dx: 100.0, dy: 0.0 }));
        c.up(6, 1300.0, 600.0, 3.0);
        assert!(c.take().contains(&mouse(MouseButton::Left, false)));
        // A drag is neither.
        c.down(7, 1200.0, 600.0, 4.0);
        c.moved(7, 1240.0, 600.0, 4.1);
        c.update(4.5);
        c.up(7, 1240.0, 600.0, 4.6);
        assert!(c.take().iter().all(|v| matches!(v, Virtual::Look { .. })));
    }

    #[test]
    fn hotbar_taps_select_and_double_tap_swaps() {
        let mut c = ipad();
        // GUI scale 4: the bar is 720 px wide, centred, 80 px tall.
        let y = 1668.0 - 40.0;
        let x0 = 1194.0 - 360.0;
        c.down(1, x0 + 80.0 * 2.5, y, 0.0);
        c.up(1, x0 + 80.0 * 2.5, y, 0.05);
        assert!(c.take().contains(&key(glfw::KEY_1 + 2, true)));
        c.down(1, x0 + 80.0 * 2.5, y, 0.2);
        c.up(1, x0 + 80.0 * 2.5, y, 0.25);
        assert!(c.take().contains(&key(glfw::F, true)));
        c.down(2, x0 + 10.0, y, 1.0);
        c.update(1.5);
        assert!(c.take().contains(&key(glfw::Q, true)));
        c.up(2, x0 + 10.0, y, 1.6);
        assert!(c.take().contains(&key(glfw::Q, false)));
    }

    #[test]
    fn toggles_swipes_drawer_and_hide() {
        let mut c = ipad();
        let sprint = find(&c, "Sprint");
        let (x, y) = center(c.buttons[sprint].rect);
        c.down(1, x, y, 0.0);
        assert!(c.take().iter().all(|v| !matches!(v, Virtual::Key { .. })));
        c.up(1, x, y, 0.1);
        assert!(c.take().contains(&key(glfw::LEFT_CONTROL, true)));
        assert!(c.buttons[sprint].on);
        // Left click, slid onto right click.
        let (lx, ly) = center(c.buttons[find(&c, "Left\nClick")].rect);
        let (rx, ry) = center(c.buttons[find(&c, "Right\nClick")].rect);
        c.down(2, lx, ly, 1.0);
        c.moved(2, rx, ry, 1.1);
        let v = c.take();
        assert!(v.contains(&mouse(MouseButton::Left, false)));
        assert!(v.contains(&mouse(MouseButton::Right, true)));
        c.up(2, rx, ry, 1.2);
        assert!(c.take().contains(&mouse(MouseButton::Right, false)));
        // Drawer children appear only when opened.
        let chat = find(&c, "Chat");
        assert!(!c.visible(chat));
        let (mx, my) = center(c.buttons[find(&c, "More")].rect);
        c.down(3, mx, my, 2.0);
        c.up(3, mx, my, 2.1);
        assert!(c.visible(chat));
        // Hide GUI keeps the buttons that undo it.
        let hide = find(&c, "Hide\nGUI");
        let (hx, hy) = center(c.buttons[hide].rect);
        c.down(4, hx, hy, 3.0);
        c.up(4, hx, hy, 3.1);
        assert!(c.visible(hide) && !c.visible(sprint) && !c.joystick_visible(0));
    }

    #[test]
    fn menus_move_the_cursor_and_tap_left_clicks() {
        let mut c = ipad();
        c.set_grabbing(false);
        c.down(1, 400.0, 300.0, 0.0);
        c.moved(1, 420.0, 300.0, 0.1);
        let v = c.take();
        assert!(v.contains(&Virtual::Cursor { x: 400.0, y: 300.0 }));
        assert!(v.contains(&Virtual::Cursor { x: 420.0, y: 300.0 }));
        c.up(1, 420.0, 300.0, 0.15);
        assert!(c.take().is_empty(), "moved out of the click box");
        c.down(1, 400.0, 300.0, 1.0);
        c.up(1, 400.0, 300.0, 1.05);
        assert!(c.take().contains(&mouse(MouseButton::Left, true)));
    }

    #[test]
    fn version_7_layout_loads() {
        let json = r#"{"version":7,"scaledAt":100,"mDrawerDataList":[],
            "mControlDataList":[{"name":"Freecam","keycodes":[293,0,0,0],"width":50,"height":50,
              "dynamicX":"0.5 * ${screen_width} - ${width}","dynamicY":"${bottom}",
              "isToggle":true,"bgColor":1291845632,"cornerRadius":0,"displayInGame":true,
              "displayInMenu":false}],
            "mJoystickDataList":[{"width":310.5,"height":325.5,"forwardLock":true,
              "dynamicX":"0.087481  * ${screen_width}","dynamicY":"0.978297  * ${screen_height} - ${height}",
              "bgColor":1291845632,"strokeColor":4294967295}]}"#;
        let l = LayoutData::parse(json, (1194.0, 834.0)).unwrap();
        assert_eq!(l.joysticks[0].data.height, 310.5, "made square");
        let mut c = PojavControls::new(l);
        c.set_screen(2388.0, 1668.0, 2.0, 4.0);
        c.set_grabbing(true);
        let b = &c.buttons[0];
        assert!((b.rect.x - (597.0 - 50.0)).abs() < 1e-3);
        assert!((b.rect.y - (834.0 - 50.0)).abs() < 1e-3);
        assert_eq!(c.joysticks[0].data.stroke_color, 0xFFFF_FFFF);
        // The joystick keeps its bottom where it was before it was squared.
        let j = c.joysticks[0].rect;
        assert!((j.y - (0.978_297 * 834.0 - 325.5)).abs() < 1e-2, "{j:?}");
        let (x, y) = center(b.rect);
        c.down(1, x, y, 0.0);
        c.up(1, x, y, 0.1);
        assert!(c.take().contains(&key(293, true)));
        assert!(LayoutData::parse(r#"{"mGameMappingList":[]}"#, (1.0, 1.0)).is_err());
    }

    #[test]
    fn gamepad_mapping_and_sticks() {
        let json = r#"{"version":1,"mGameMappingList":[{"gamepad_button":0,"keycode":32},
            {"gamepad_button":11,"keycode":-340},{"gamepad_button":350,"keycode":-3}],
            "mMenuMappingList":[{"gamepad_button":0,"keycode":-3}]}"#;
        let mut g = Gamepad::parse(json).unwrap();
        let mut c = ipad();
        g.button(&mut c, pad::A, true);
        assert_eq!(c.take(), vec![key(glfw::SPACE, true)]);
        g.button(&mut c, pad::DPAD_UP, true);
        g.button(&mut c, pad::DPAD_UP, false);
        assert_eq!(c.take(), vec![key(glfw::LEFT_SHIFT, true)], "sneak toggles");
        g.left_stick(&mut c, 0.1, 0.9);
        assert!(c.take().contains(&key(glfw::W, true)));
        g.right_stick(&c, 1.0, 0.0);
        g.tick(&mut c, 0.0);
        g.tick(&mut c, 1.0 / 60.0);
        assert!(c.take().contains(&Virtual::Look { dx: 36.0, dy: 0.0 }));
        c.set_grabbing(false);
        g.button(&mut c, pad::A, true);
        assert!(c.take().contains(&mouse(MouseButton::Left, true)));
    }
}

#[cfg(test)]
mod user_files {
    use super::*;

    /// The user's own layout and controller mapping from Pojav (Amethyst) on their iPad.
    #[test]
    fn users_pojav_files_load() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/pojav/");
        let text = std::fs::read_to_string(format!("{dir}touch-layout-v7.json")).unwrap();
        let l = LayoutData::parse(&text, (1194.0, 834.0)).unwrap();
        assert_eq!(l.buttons.len(), 50);
        assert_eq!(l.joysticks.len(), 1);
        let mut c = PojavControls::new(l);
        c.set_screen(2388.0, 1668.0, 2.0, 4.0);
        c.set_grabbing(true);
        for b in &c.buttons {
            let r = b.rect;
            assert!(
                r.x > -1.0 && r.y > -1.0 && r.x + r.w < 1195.0 && r.y + r.h < 835.0,
                "{} at {r:?}",
                b.label()
            );
        }
        let g = Gamepad::parse(&std::fs::read_to_string(format!("{dir}gamepad.json")).unwrap())
            .unwrap();
        assert_eq!(g.game.len(), 16);
    }
}
