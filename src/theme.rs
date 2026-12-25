//! Looks (Retro, Apple, Mixed) in light and dark, plus the buttons and panels that follow them.

use crate::scene;
use eframe::egui::{
    self, epaint::RectShape, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Painter, Pos2, Rect, Response, Sense,
    Stroke, StrokeKind, TextStyle, TextureHandle, TextureOptions, Ui, Vec2,
};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    Retro,
    Apple,
    Mixed,
}

/// Every colour the app uses for the current look.
#[derive(Clone, Copy)]
pub struct Pal {
    pub look: Look,
    pub dark: bool,
    pub face: Color32,
    /// Lists and cards sit on this.
    pub pane: Color32,
    pub field: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub line: Color32,
    pub acc: Color32,
    pub hi: Color32,
    pub lo: Color32,
    pub edge: Color32,
    pub desk: Color32,
    pub good: Color32,
    pub bad: Color32,
    pub warn: Color32,
    pub gold: Color32,
    pub info: Color32,
}

const fn c(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

const RETRO_LIGHT: Pal = Pal {
    look: Look::Retro, dark: false, face: c(0xdbd0c6), pane: c(0xf8e9df), field: c(0xfffaf5), text: c(0x2c2622), muted: c(0x594e46), line: c(0xe3d1c5),
    acc: c(0x1d2a9b), hi: c(0xfffaf3), lo: c(0x9a8e84), edge: c(0x3a332e), desk: c(0x2f9d97),
    good: c(0x17682c), bad: c(0xad1f17), warn: c(0x7c4d00), gold: c(0x6e4a00), info: c(0x0b5a80),
};
const RETRO_DARK: Pal = Pal {
    look: Look::Retro, dark: true, face: c(0x383a43), pane: c(0x1c1d23), field: c(0x1c1d23), text: c(0xf0ece6), muted: c(0xb3b2b8), line: c(0x30323a),
    acc: c(0x5a45c4), hi: c(0x62656f), lo: c(0x212229), edge: c(0x08080b), desk: c(0x101216),
    good: c(0x79e08f), bad: c(0xff9a8f), warn: c(0xffc861), gold: c(0xffd75e), info: c(0x86d3ff),
};
const APPLE_LIGHT: Pal = Pal {
    look: Look::Apple, dark: false, face: c(0xf4f4f6), pane: c(0xffffff), field: c(0xffffff), text: c(0x1d1d1f), muted: c(0x3f3f46), line: c(0xc9d3dc),
    acc: c(0x0068da), hi: c(0xffffff), lo: c(0xdadae0), edge: c(0x8fa3b8), desk: c(0xa9c8e8),
    good: c(0x0c4f1d), bad: c(0x8f130c), warn: c(0x5c3500), gold: c(0x5a3d00), info: c(0x043f77),
};
const APPLE_DARK: Pal = Pal {
    look: Look::Apple, dark: true, face: c(0x2a2a2d), pane: c(0x1c1c1f), field: c(0x141417), text: c(0xf5f5f7), muted: c(0xd0d0d8), line: c(0x46505f),
    acc: c(0x0a66d8), hi: c(0x6a6a72), lo: c(0x3e3e43), edge: c(0x55606f), desk: c(0x142238),
    good: c(0x6ff08e), bad: c(0xffa69e), warn: c(0xffc861), gold: c(0xffdc73), info: c(0x93d0ff),
};
const MIX_LIGHT: Pal = Pal { look: Look::Mixed, muted: c(0x40372f), good: c(0x0c4f1d), bad: c(0x8f130c), warn: c(0x5c3500), gold: c(0x5a3d00), info: c(0x043f77), line: c(0xb9a99c), ..RETRO_LIGHT };
const MIX_DARK: Pal = Pal { look: Look::Mixed, muted: c(0xd3d1d8), good: c(0x6ff08e), bad: c(0xffa69e), gold: c(0xffdc73), info: c(0x93d0ff), line: c(0x4a4c59), lo: c(0x4a4c57), ..RETRO_DARK };

impl Pal {
    pub fn of(look: Look, dark: bool) -> Self {
        match (look, dark) {
            (Look::Retro, false) => RETRO_LIGHT,
            (Look::Retro, true) => RETRO_DARK,
            (Look::Apple, false) => APPLE_LIGHT,
            (Look::Apple, true) => APPLE_DARK,
            (Look::Mixed, false) => MIX_LIGHT,
            (Look::Mixed, true) => MIX_DARK,
        }
    }

    pub fn glass(&self) -> bool {
        self.look != Look::Retro
    }

    /// Fill of lists, cards and bars: see-through on glass, solid on Retro.
    pub fn pane_fill(&self) -> Color32 {
        match (self.look, self.dark) {
            (Look::Retro, _) => self.pane,
            (Look::Apple, _) => alpha(self.pane, 158),
            (Look::Mixed, false) => alpha(self.pane, 176),
            (Look::Mixed, true) => alpha(self.pane, 160),
        }
    }

    fn rim(&self) -> Stroke {
        Stroke::new(1.2_f32, if self.dark { white(52) } else { white(225) })
    }
}

fn alpha(c: Color32, a: u8) -> Color32 {
    // Scales all four channels, which is how egui blends; from_rgba_unmultiplied comes out too bright.
    c.gamma_multiply_u8(a)
}

fn white(a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(a, a, a, a)
}

thread_local! {
    static PAL: Cell<Pal> = const { Cell::new(MIX_LIGHT) };
    static BACK: RefCell<Option<Backdrop>> = const { RefCell::new(None) };
}

/// Colours of the look on screen right now.
pub fn pal() -> Pal {
    PAL.with(|p| p.get())
}

// ======================= Backdrop and glass =======================

struct Backdrop {
    key: (Look, bool),
    sharp: TextureHandle,
    soft: TextureHandle,
    aspect: f32,
    screen: Rect,
}

impl Backdrop {
    /// Which part of the picture is behind `r`, when it covers the whole window.
    fn uv(&self, r: Rect) -> Rect {
        let s = self.screen;
        let (w, h) = if s.width() / s.height() > self.aspect { (s.width(), s.width() / self.aspect) } else { (s.height() * self.aspect, s.height()) };
        let img = Rect::from_center_size(s.center(), Vec2::new(w, h));
        let f = |p: Pos2| Pos2::new((p.x - img.left()) / w, (p.y - img.top()) / h);
        Rect::from_min_max(f(r.min), f(r.max))
    }
}

/// Paint whatever sits behind the windows.
pub fn paint_backdrop(ctx: &egui::Context, painter: &Painter, screen: Rect) {
    let p = pal();
    if !p.glass() {
        painter.rect_filled(screen, 0.0, p.desk);
        return;
    }
    BACK.with(|b| {
        let mut b = b.borrow_mut();
        let key = (p.look, p.dark);
        if b.as_ref().is_none_or(|b| b.key != key) {
            let (img, soft, sharp_opt) = if p.look == Look::Apple {
                let img = scene::lake(p.dark);
                let soft = scene::soften(&img, 1, 4);
                (img, soft, TextureOptions::LINEAR)
            } else {
                let img = scene::market(p.dark);
                let soft = scene::soften(&img, 4, 1);
                (img, soft, TextureOptions::NEAREST)
            };
            *b = Some(Backdrop {
                key,
                aspect: img.size[0] as f32 / img.size[1] as f32,
                sharp: ctx.load_texture("scene", img, sharp_opt),
                soft: ctx.load_texture("scene-soft", soft, TextureOptions::LINEAR),
                screen,
            });
        }
        let b = b.as_mut().unwrap();
        b.screen = screen;
        painter.image(b.sharp.id(), screen, b.uv(screen), Color32::WHITE);
    });
    if p.look == Look::Apple {
        bubbles(ctx, painter, screen);
    }
}

/// Soap bubbles that drift slowly over the lake.
fn bubbles(ctx: &egui::Context, painter: &Painter, screen: Rect) {
    let t = ctx.input(|i| i.time) as f32;
    let k = (screen.width() / 1400.0).max(screen.height() / 900.0);
    for (i, (x, y, r)) in [(150.0, 420.0, 74.0), (300.0, 690.0, 40.0), (1230.0, 520.0, 92.0), (1090.0, 760.0, 46.0), (520.0, 150.0, 34.0), (890.0, 250.0, 52.0), (640.0, 790.0, 58.0)].into_iter().enumerate() {
        let a = t * (0.11 + 0.02 * (i % 3) as f32) + i as f32 * 1.7;
        let at = screen.center() + Vec2::new((x - 700.0) * k + a.sin() * 22.0, (y - 450.0) * k + (a * 0.8).cos() * 24.0);
        let r = r * k;
        painter.circle_filled(at, r, white(10));
        painter.circle_stroke(at, r - 3.0, Stroke::new(6.0_f32, alpha(c(0xffd3f0), 34)));
        painter.circle_stroke(at, r - 1.0, Stroke::new(3.0_f32, alpha(c(0xbfe6ff), 46)));
        painter.circle_stroke(at, r, Stroke::new(1.3_f32, white(150)));
        let shine: Vec<Pos2> = (0..=10).map(|n| 3.6 + n as f32 * 0.07).map(|a: f32| at + Vec2::angled(a) * (r * 0.76)).collect();
        painter.add(egui::Shape::line(shine, Stroke::new(r * 0.08, white(190))));
    }
}

/// A whole window: frosted glass over the scene, or a raised Retro window.
pub fn window(painter: &Painter, r: Rect) {
    let p = pal();
    if !p.glass() {
        painter.rect_filled(r.translate(Vec2::splat(6.0)), 0.0, Color32::from_black_alpha(70));
        painter.rect_filled(r, 0.0, p.face);
        bevel(painter, r, true);
        return;
    }
    let cr = CornerRadius::same(26);
    painter.add(RectShape::filled(r.translate(Vec2::new(0.0, 10.0)).expand(4.0), cr, Color32::from_black_alpha(if p.dark { 110 } else { 60 })).with_blur_width(34.0));
    BACK.with(|b| {
        if let Some(b) = b.borrow().as_ref() {
            painter.add(RectShape::filled(r, cr, Color32::WHITE).with_texture(b.soft.id(), b.uv(r)));
        }
    });
    painter.rect_filled(r, cr, alpha(p.face, if p.dark { 66 } else { 56 }));
    painter.rect_stroke(r.shrink(0.6), cr, p.rim(), StrokeKind::Inside);
}

/// Two-tone edge of the old windows: raised or pressed in.
pub fn bevel(painter: &Painter, r: Rect, raised: bool) {
    let p = pal();
    let (a, b) = if raised { (p.hi, p.edge) } else { (p.edge, p.hi) };
    let r = r.shrink(0.5);
    for (i, (tl, br)) in [(a, b), (if raised { p.face } else { p.lo }, if raised { p.lo } else { p.face })].into_iter().enumerate() {
        let r = r.shrink(i as f32);
        painter.line_segment([r.left_bottom(), r.left_top()], Stroke::new(1.0_f32, tl));
        painter.line_segment([r.left_top(), r.right_top()], Stroke::new(1.0_f32, tl));
        painter.line_segment([r.right_top(), r.right_bottom()], Stroke::new(1.0_f32, br));
        painter.line_segment([r.right_bottom(), r.left_bottom()], Stroke::new(1.0_f32, br));
    }
}

/// Frame for lists, side panels and bars.
pub fn pane() -> egui::Frame {
    let p = pal();
    if p.glass() {
        egui::Frame::new().fill(p.pane_fill()).corner_radius(18).inner_margin(Margin::symmetric(14, 10)).stroke(p.rim())
    } else {
        egui::Frame::new().fill(p.pane).inner_margin(Margin::symmetric(10, 8)).stroke(Stroke::new(1.0_f32, p.edge))
    }
}

// ======================= Buttons =======================

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Normal,
    Main,
    Small,
    Tab(bool),
}

fn paint_button(ui: &mut Ui, text: String, kind: Kind, color: Option<Color32>) -> Response {
    let p = pal();
    let font = if kind == Kind::Small { FontId::proportional(TextStyle::Body.resolve(ui.style()).size - 1.0) } else { TextStyle::Button.resolve(ui.style()) };
    let pad = match kind {
        Kind::Small => Vec2::new(8.0, 2.0),
        Kind::Tab(_) => Vec2::new(11.0, 5.0),
        _ => Vec2::new(13.0, 5.0),
    };
    let filled = kind == Kind::Main || (kind == Kind::Tab(true) && !p.glass());
    let ink = if filled { Color32::WHITE } else { color.unwrap_or(p.text) };
    let galley = ui.painter().layout_no_wrap(text, font, ink);
    let (rect, resp) = ui.allocate_exact_size(galley.size() + pad * 2.0, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), galley.text()));
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let hover = ui.ctx().animate_bool_with_time(resp.id.with("hover"), resp.hovered(), 0.12);
    let press = ui.ctx().animate_bool_with_time(resp.id.with("press"), resp.is_pointer_button_down_on(), 0.07);
    let painter = ui.painter();
    if p.glass() {
        let r = rect.expand(hover * 1.6 - press * 2.6);
        let cr = CornerRadius::same((r.height() / 2.0) as u8);
        if kind != Kind::Tab(false) {
            painter.add(RectShape::filled(r.translate(Vec2::new(0.0, 2.0)), cr, Color32::from_black_alpha(if p.dark { 90 } else { 48 })).with_blur_width(6.0));
            let fill = match kind {
                Kind::Main => p.acc,
                _ if p.dark => c(0x54555f),
                _ => alpha(c(0xf6f4f2), 235),
            };
            painter.rect_filled(r, cr, fill);
            // Light catching the top of the bubble
            let top = Rect::from_min_max(r.min + Vec2::new(5.0, 2.0), Pos2::new(r.right() - 5.0, r.top() + r.height() * 0.42));
            painter.rect_filled(top, cr, white(if kind == Kind::Main || p.dark { 26 } else { 150 }));
            painter.rect_stroke(r, cr, Stroke::new(1.0_f32, white(if kind == Kind::Main || p.dark { 90 } else { 255 })), StrokeKind::Inside);
        } else if hover > 0.0 {
            painter.rect_filled(r, cr, white((60.0 * hover) as u8));
        }
    } else {
        painter.rect_filled(rect, 0.0, if filled { p.acc } else if hover > 0.5 && !p.dark { p.hi } else { p.face });
        bevel(painter, rect, press < 0.5);
    }
    let shift = if !p.glass() && press > 0.5 { Vec2::splat(1.0) } else { Vec2::ZERO };
    painter.galley(rect.min + pad + shift, galley, ink);
    if resp.has_focus() {
        painter.rect_stroke(rect.expand(2.0), if p.glass() { 14.0 } else { 0.0 }, Stroke::new(1.5_f32, p.acc), StrokeKind::Outside);
    }
    resp
}

pub fn btn(ui: &mut Ui, text: impl Into<String>) -> Response {
    paint_button(ui, text.into(), Kind::Normal, None)
}

pub fn main_btn(ui: &mut Ui, text: impl Into<String>) -> Response {
    paint_button(ui, text.into(), Kind::Main, None)
}

pub fn small_btn(ui: &mut Ui, text: impl Into<String>) -> Response {
    paint_button(ui, text.into(), Kind::Small, None)
}

pub fn tab(ui: &mut Ui, text: impl Into<String>, on: bool, color: Option<Color32>) -> Response {
    paint_button(ui, text.into(), Kind::Tab(on), color)
}

/// Pick one of a few options.
pub fn choose<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
    for (v, label) in options {
        if tab(ui, *label, value == v, None).clicked() && value != v {
            *value = *v;
            changed = true;
        }
    }
    changed
}

/// Tick box on Retro, sliding switch on glass.
pub fn check(ui: &mut Ui, on: &mut bool, text: &str) -> Response {
    let p = pal();
    if !p.glass() {
        return ui.checkbox(on, text);
    }
    let galley = ui.painter().layout_no_wrap(text.into(), TextStyle::Body.resolve(ui.style()), p.text);
    let size = Vec2::new(34.0 + 8.0 + galley.size().x, galley.size().y.max(20.0));
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *on, text));
    let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.16);
    let track = Rect::from_min_size(Pos2::new(rect.left(), rect.center().y - 10.0), Vec2::new(34.0, 20.0));
    let off = if p.dark { c(0x4c4c55) } else { c(0xb4b0ad) };
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t) as u8;
    let on_c = c(0x2fae4e);
    let painter = ui.painter();
    painter.rect_filled(track, 10.0, Color32::from_rgb(mix(off.r(), on_c.r()), mix(off.g(), on_c.g()), mix(off.b(), on_c.b())));
    let knob = Pos2::new(track.left() + 10.0 + 14.0 * t, track.center().y);
    painter.circle_filled(knob + Vec2::new(0.0, 1.0), 8.2, Color32::from_black_alpha(60));
    painter.circle_filled(knob, 8.0, Color32::WHITE);
    painter.galley(Pos2::new(track.right() + 8.0, rect.center().y - galley.size().y / 2.0), galley, p.text);
    resp
}

// ======================= Applying a look =======================

pub fn apply(ctx: &egui::Context, look: Look, dark: bool) {
    let p = Pal::of(look, dark);
    PAL.with(|c| c.set(p));

    // The chosen font goes first; egui's own fonts still supply symbols like stars and arrows.
    let mut fonts = FontDefinitions::default();
    let (name, bytes): (&str, &'static [u8]) = if look == Look::Apple {
        ("inter", include_bytes!("../assets/fonts/Inter-Medium.ttf"))
    } else {
        ("dotgothic", include_bytes!("../assets/fonts/DotGothic16-Regular.ttf"))
    };
    fonts.font_data.insert(name.into(), FontData::from_static(bytes).into());
    fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, name.into());
    ctx.set_fonts(fonts);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(9.0, 3.0);
    style.spacing.interact_size.y = 28.0;
    style.animation_time = 0.16;
    let body = if look == Look::Apple { 14.0 } else { 16.0 };
    for (ts, size) in [(TextStyle::Body, body), (TextStyle::Button, body), (TextStyle::Small, body - 2.0), (TextStyle::Heading, body + 5.0)] {
        style.text_styles.insert(ts, FontId::proportional(size));
    }

    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    let glass = p.glass();
    let round = CornerRadius::same(if glass { 13 } else { 0 });
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.info;
    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = p.face;
    v.window_stroke = Stroke::new(1.0_f32, if glass { p.line } else { p.edge });
    v.window_corner_radius = CornerRadius::same(if glass { 16 } else { 0 });
    v.menu_corner_radius = v.window_corner_radius;
    v.extreme_bg_color = if glass { alpha(p.field, 215) } else { p.field };
    v.faint_bg_color = alpha(p.text, 11);
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.bad;
    v.selection.bg_fill = p.acc;
    v.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
    v.striped = false;
    let button = match (glass, dark) {
        (true, false) => alpha(p.field, 225),
        (true, true) => c(0x45464f),
        _ => p.field,
    };
    let edge = if glass { Stroke::new(1.0_f32, if dark { white(50) } else { alpha(p.edge, 90) }) } else { Stroke::new(1.0_f32, p.edge) };
    for (w, line) in [
        (&mut v.widgets.noninteractive, Stroke::new(1.0_f32, p.line)),
        (&mut v.widgets.inactive, edge),
        (&mut v.widgets.hovered, Stroke::new(1.5_f32, p.acc)),
        (&mut v.widgets.active, Stroke::new(2.0_f32, p.acc)),
        (&mut v.widgets.open, Stroke::new(1.5_f32, p.acc)),
    ] {
        w.bg_fill = button;
        w.weak_bg_fill = button;
        w.bg_stroke = line;
        w.fg_stroke = Stroke::new(1.5_f32, p.text);
        w.corner_radius = round;
        w.expansion = 0.0;
    }
    // Row highlight under the mouse
    v.widgets.hovered.bg_fill = alpha(p.acc, 45);
    style.visuals = v;
    ctx.set_style(style);
}
