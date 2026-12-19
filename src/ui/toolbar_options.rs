//! Keyboard and pointer controls for the dimming slider.
use super::{contrast::Contrast, settings::Language};
use gpui::{Context, FocusHandle, FontWeight, MouseButton, Window, WindowAppearance, div, prelude::*, px, rgb};

pub(crate) const DIMMING_WIDTH: i32 = 250;
pub(crate) const DIMMING_HEIGHT: i32 = 86;
const INSET: f32 = 13.; // 1 DIP border and 12 DIP padding
const RAIL_INSET: f32 = 16.;
const MAX_LEVEL: u8 = 60;

#[derive(Clone, Copy)]
struct Track {
    span: f32,
}

impl Track {
    fn new(client_width: f32) -> Self {
        Self { span: (client_width - 2. * (INSET + RAIL_INSET)).max(0.) }
    }

    fn progress(&self, level: u8) -> f32 {
        self.span * f32::from(level) / f32::from(MAX_LEVEL)
    }

    #[cfg(test)]
    fn level_at(&self, x: f32) -> Option<u8> {
        (self.span > 0.).then(|| {
            (((x - INSET - RAIL_INSET) / self.span).clamp(0., 1.) * f32::from(MAX_LEVEL)).round() as u8
        })
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Event {
    Preview(u8),
    Save(u8),
    Close,
    Blur,
}
#[derive(Clone, Copy, PartialEq)]
struct ScreenRail {
    left: f32,
    right: f32,
}

impl ScreenRail {
    fn from_client(origin: f32, width: f32, scale: f32) -> Self {
        let inset = (INSET + RAIL_INSET) * scale;
        Self { left: (origin + inset).round(), right: (origin + width - inset).round() }
    }
}

#[derive(Default)]
struct DragTrack {
    last_screen_x: Option<i32>,
    rail: Option<ScreenRail>,
    pivot: Option<(f32, f32)>,
}

impl DragTrack {
    // Reconcile before mapping any new position, even if no movement follows.
    // A pivot on or beyond an endpoint cannot reach both ends monotonically.
    fn reflow(active: &mut Option<Self>, rail: ScreenRail, current: u8) -> Option<Event> {
        let drag = active.as_mut()?;
        if drag.rail == Some(rail) { return None; }
        if let Some(x) = drag.last_screen_x {
            let x = x as f32;
            if x <= rail.left || x >= rail.right {
                *active = None;
                return Some(Event::Save(current));
            }
            drag.pivot = Some((x, f32::from(current)));
        }
        drag.rail = Some(rail);
        None
    }

    fn sample(&mut self, screen_x: i32) -> Option<u8> {
        let rail = self.rail?;
        let span = rail.right - rail.left;
        if span <= 0. { return None; }
        if self.last_screen_x == Some(screen_x) { return None; }
        self.last_screen_x = Some(screen_x);
        let x = screen_x as f32;
        let max = f32::from(MAX_LEVEL);
        let level = match self.pivot {
            None => max * (x - rail.left) / span,
            Some((pivot, value)) if x < pivot => {
                value * (1. - (pivot - x) / (pivot - rail.left))
            }
            Some((pivot, value)) => {
                value + (max - value) * (x - pivot) / (rail.right - pivot)
            }
        };
        Some(level.clamp(0., max).round() as u8)
    }
}

pub(crate) struct Options {
    value: u8,
    dragging: Option<DragTrack>,
    client_left: fn(&Window) -> Option<f32>,
    track_hovered: bool,
    focus: FocusHandle,
    keyboard_focus: bool,
    lang: Language,
    emit: Box<dyn Fn(Event)>,
}
impl Options {
    pub(crate) fn new(
        value: u8,
        lang: Language,
        keyboard_focus: bool,
        client_left: fn(&Window) -> Option<f32>,
        emit: impl Fn(Event) + 'static,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(w);
        Self { value, dragging: None, client_left, track_hovered: false, focus, keyboard_focus, lang, emit: Box::new(emit) }
    }

    pub(crate) fn focus_ring_visible(&self, window: &Window) -> bool {
        self.keyboard_focus && self.focus.is_focused(window)
    }

    pub(crate) fn reflow_drag(&mut self, left: f32, width: f32, scale: f32, cx: &mut Context<Self>) {
        let rail = ScreenRail::from_client(left, width, scale);
        if let Some(event) = DragTrack::reflow(&mut self.dragging, rail, self.value) {
            (self.emit)(event);
            cx.notify();
        }
    }

    fn slide(&mut self, x: f32, w: &Window, save: bool, cx: &mut Context<Self>) {
        let scale = w.scale_factor();
        let mapped = if let Some(origin) = (self.client_left)(w) {
            self.reflow_drag(origin, f32::from(w.viewport_size().width) * scale, scale, cx);
            let Some(drag) = self.dragging.as_mut() else { return };
            drag.sample((origin + x * scale).round() as i32)
        } else { None };
        let Some(value) = mapped.or_else(|| save.then_some(self.value)) else { return };
        if save || self.value != value {
            self.value = value;
            (self.emit)(if save { Event::Save(value) } else { Event::Preview(value) });
            cx.notify();
        }
    }
}
fn knob_accent_size(dragging: bool, hovered: bool) -> f32 {
    match (dragging, hovered) {
        (true, _) => 10.,
        (false, true) => 14.,
        (false, false) => 12.,
    }
}

#[test]
fn dimming_knob_accent_distinguishes_hover_and_press() {
    assert_eq!(knob_accent_size(false, false), 12.);
    assert_eq!(knob_accent_size(false, true), 14.);
    assert_eq!(knob_accent_size(true, true), 10.);
}

struct DimmingColors {
    surface: u32,
    text: u32,
    edge: u32,
    muted: u32,
    accent: u32,
    focus: u32,
    hover: u32,
    pressed: u32,
}

fn dimming_colors(dark: bool, contrast: Option<Contrast>) -> DimmingColors {
    let [surface, text, edge, muted, accent, focus, hover, pressed] = if let Some(c) = contrast {
        [c.surface, c.text, c.text, c.text, c.selection, c.text, c.surface, c.surface]
    } else if dark {
        [0x2b2b2b, 0xf5f5f5, 0x494949, 0xbababa, 0x79bcff, 0xffffff, 0x3b3b3b, 0x454545]
    } else {
        [0xffffff, 0x1b1b1b, 0xdbdbdb, 0x515151, 0x005a9e, 0x111111, 0xededed, 0xe0e0e0]
    };
    DimmingColors { surface, text, edge, muted, accent, focus, hover, pressed }
}

#[test]
fn dimming_prefers_the_system_contrast_palette_in_both_appearances() {
    let contrast = Contrast { surface: 0x112233, text: 0xeeeeee, selection: 0x00cc00, selection_text: 0, disabled: 0 };
    for dark in [false, true] {
        let colors = dimming_colors(dark, Some(contrast));
        assert_eq!((colors.surface, colors.text, colors.accent, colors.focus),
            (contrast.surface, contrast.text, contrast.selection, contrast.text));
    }
    assert_ne!(dimming_colors(false, None).surface, dimming_colors(true, None).surface);
}

#[test]
fn stationary_drag_keeps_its_value_but_movement_uses_the_current_rail() {
    let original = ScreenRail { left: 329., right: 521. };
    for changed in [ScreenRail { left: 329., right: 485. }, ScreenRail { left: 369., right: 561. }] {
        for direction in [-1, 1] {
            let mut active = Some(DragTrack::default());
            assert!(DragTrack::reflow(&mut active, original, 30).is_none());
            assert_eq!(active.as_mut().unwrap().sample(425), Some(30));
            assert!(DragTrack::reflow(&mut active, changed, 30).is_none());
            let drag = active.as_mut().unwrap();
            assert_eq!(drag.sample(425), None);
            let mut value = 30;
            for distance in [1, 8, 16] {
                let next = drag.sample(425 + direction * distance).unwrap();
                assert!(if direction < 0 { next <= value } else { next >= value });
                value = next;
            }
            assert!(if direction < 0 { value < 30 } else { value > 30 });
            assert_eq!(drag.sample(changed.right as i32), Some(60));
            assert_eq!(drag.sample(changed.left as i32), Some(0));
        }
    }
}

#[test]
fn reflow_finishes_once_at_or_beyond_either_end_but_not_on_an_unchanged_rail() {
    for scale in [1, 2] {
        let rail = |left: i32| ScreenRail::from_client(((left - 29) * scale) as f32,
            (250 * scale) as f32, scale as f32);
        for left in [449, 425, 233, 209] {
            let mut active = Some(DragTrack::default());
            assert!(DragTrack::reflow(&mut active, rail(329), 14).is_none());
            assert_eq!(active.as_mut().unwrap().sample(425 * scale), Some(30));
            assert!(matches!(DragTrack::reflow(&mut active, rail(left), 30), Some(Event::Save(30))));
            assert!(active.is_none());
            assert!(DragTrack::reflow(&mut active, rail(left), 30).is_none());
            for (x, level) in [(left, 0), (left + 192, 60)] {
                active = Some(DragTrack::default());
                assert!(DragTrack::reflow(&mut active, rail(left), 30).is_none());
                assert_eq!(active.as_mut().unwrap().sample(x * scale), Some(level));
                assert_eq!(active.as_mut().unwrap().sample((left - 8) * scale), Some(0));
                assert!(DragTrack::reflow(&mut active, rail(left), 0).is_none());
                assert_eq!(active.as_mut().unwrap().sample((left + 96) * scale), Some(30));
            }
        }
    }
}

#[test]
fn track_rendering_and_pointer_input_use_the_same_endpoints() {
    for width in [DIMMING_WIDTH as f32, 112.] {
        let track = Track::new(width);
        for level in 0..=MAX_LEVEL {
            let center = INSET + RAIL_INSET + track.progress(level);
            assert_eq!(track.level_at(center), Some(level));
        }
        assert_eq!(track.level_at(0.), Some(0));
        assert_eq!(track.level_at(width), Some(MAX_LEVEL));
    }
    let track = Track::new(DIMMING_WIDTH as f32);
    assert_eq!(track.span, 192.);
    assert_eq!(track.level_at(125.), Some(30));
    assert_eq!(Track::new(58.).level_at(29.), None);
}

#[test]
#[ignore = "opens a synthetic GPUI dimming popup; dispatches keys only to that window"]
fn dimming_popup_keyboard_dispatch_emits_save_and_close() {
    use gpui::{AppContext, Bounds, Keystroke, WindowBounds, WindowOptions, size};
    use std::{cell::{Cell, RefCell}, rc::Rc};

    let passed = Rc::new(Cell::new(false));
    let result = passed.clone();
    gpui::Application::new().run(move |cx| {
        cx.open_window(WindowOptions {
            titlebar: None,
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None,
                size(px(DIMMING_WIDTH as f32), px(DIMMING_HEIGHT as f32)), cx))),
            ..Default::default()
        }, move |window, cx| {
            let events = Rc::new(RefCell::new(Vec::new()));
            let observed = events.clone();
            let view = cx.new(|cx| Options::new(30, Language(false), false, |_| Some(0.), move |event| {
                observed.borrow_mut().push(match event {
                    Event::Preview(n) => ("preview", n),
                    Event::Save(n) => ("save", n),
                    Event::Close => ("close", 0),
                    Event::Blur => ("blur", 0),
                });
            }, window, cx));
            let popup = view.clone();
            window.on_next_frame(move |window, cx| {
                assert_eq!(popup.read(cx).value, 30);
                assert!(popup.read(cx).focus.is_focused(window));
                assert!(!popup.read(cx).focus_ring_visible(window));
                for (keys, handled) in [("ctrl-right", false), ("right", true), ("left", true), ("escape", true)] {
                    assert_eq!(window.dispatch_keystroke(Keystroke::parse(keys).unwrap(), cx), handled, "{keys}");
                    if keys == "right" { assert!(popup.read(cx).focus_ring_visible(window)); }
                }
                assert_eq!(events.borrow().as_slice(), [("save", 31), ("save", 30), ("close", 0)]);
                assert_eq!(popup.read(cx).value, 30);
                result.set(true);
                cx.quit();
            });
            view
        }).unwrap();
    });
    assert!(passed.get());
}

impl Render for Options {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = matches!(w.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
        let colors = dimming_colors(dark, cx.try_global::<Contrast>().copied());
        let track = Track::new(w.viewport_size().width.into());
        let progress = track.progress(self.value);
        let finish_drag = |v: &mut Self, e: &gpui::MouseUpEvent, w: &mut Window, cx: &mut Context<Self>| {
            if v.dragging.is_some() {
                v.slide(e.position.x.into(), w, true, cx);
                v.dragging = None;
            }
        };
        div().id("options").track_focus(&self.focus).size_full().flex().flex_col().p(px(INSET - 1.))
            .rounded(px(8.)).border_1().border_color(rgb(colors.edge))
            .bg(rgb(colors.surface)).text_color(rgb(colors.text)).text_size(px(13.))
            .font_family("Segoe UI")
            .on_key_down(cx.listener(|v, e: &gpui::KeyDownEvent, w, cx| {
                let m = e.keystroke.modifiers;
                if m.control || m.platform || m.alt || m.shift { return; }
                match e.keystroke.key.as_str() {
                    "escape" => {
                        if !e.is_held { (v.emit)(Event::Close); }
                    }
                    "enter" | "space" if !e.is_held => (v.emit)(Event::Close),
                    "tab" if !e.is_held => {
                        v.keyboard_focus = true;
                        cx.notify();
                    }
                    key @ ("left" | "right") => {
                        v.keyboard_focus = true;
                        v.value = if key == "left" { v.value.saturating_sub(1) } else { (v.value + 1).min(MAX_LEVEL) };
                        (v.emit)(Event::Save(v.value));
                        cx.notify();
                    }
                    _ => return,
                }
                w.prevent_default();
                cx.stop_propagation();
            }))
            .on_mouse_move(cx.listener(|v, e: &gpui::MouseMoveEvent, w, cx| {
                if v.dragging.is_some() && e.pressed_button == Some(MouseButton::Left) {
                    v.slide(e.position.x.into(), w, false, cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(finish_drag))
            .on_mouse_up_out(MouseButton::Left, cx.listener(finish_drag))
            .child(div().h(px(20.)).flex_none().flex().items_center().justify_between()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(self.lang.text("Затемнение", "Dimming")))
                .child(format!("{}%", self.value)))
            .child(
                div().id("dimming-slider").relative().w_full().h(px(32.)).flex_none().mt(px(8.))
                    .rounded(px(5.)).cursor_pointer()
                    .hover(move |s| s.bg(rgb(colors.hover)))
                    .active(move |s| s.bg(rgb(colors.pressed)))
                    .on_hover(cx.listener(|v, hovered: &bool, _, cx| {
                        if v.track_hovered != *hovered {
                            v.track_hovered = *hovered;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|v, e: &gpui::MouseDownEvent, w, cx| {
                            let track = Track::new(w.viewport_size().width.into());
                            if track.span > 0. && (v.client_left)(w).is_some() {
                                v.keyboard_focus = false;
                                v.dragging = Some(DragTrack::default());
                                v.slide(e.position.x.into(), w, false, cx);
                                cx.notify();
                            }
                        }),
                    )
                    .child(div().absolute().top(px(14.)).left(px(RAIL_INSET)).w(px(track.span))
                        .h(px(4.)).rounded_full().bg(rgb(colors.muted))
                        .child(div().w(px(progress)).h_full().rounded_full().bg(rgb(colors.accent))))
                    .child(div().absolute().top(px(5.)).left(px(RAIL_INSET + progress - 11.))
                        .size(px(22.)).rounded_full().border_1().border_color(rgb(colors.muted))
                        .bg(rgb(colors.surface)).flex().items_center().justify_center()
                        .child(div().size(px(knob_accent_size(self.dragging.is_some(), self.track_hovered)))
                            .rounded_full().bg(rgb(colors.accent))))
                    .when(self.focus_ring_visible(w), |slider| slider.child(
                        div().absolute().top_0().left_0().size_full().border_2()
                            .border_color(rgb(colors.focus)).rounded(px(5.)),
                    )),
            )
    }
}
