//! The single markup command row. Window and popup ownership stay with the host.
pub(crate) use super::ink_buttons::InputSource;
use super::{
    automation_geometry::{AutomationBounds, AutomationClientSize, automation_geometry},
    contrast::Contrast,
    settings::Language,
};
use gpui::{
    Context, FocusHandle, MouseButton, Window, WindowAppearance, div, prelude::*, px, rgb, svg,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Button {
    Pen,
    Marker,
    Rectangle,
    Ellipse,
    Shape,
    Palette,
    Width,
    Dim,
    Camera,
}
use Button::*;
const ROW: [Button; 9] = [
    Pen, Marker, Rectangle, Ellipse, Shape, Palette, Width, Dim, Camera,
];
impl Button {
    fn spec(self, l: Language) -> (&'static str, &'static str) {
        match self {
            Pen => (
                "ic_fluent_pen_24_regular.svg",
                l.text("Перо — непрозрачный штрих", "Pen — opaque stroke"),
            ),
            Marker => (
                "ic_fluent_highlight_24_regular.svg",
                l.text(
                    "Маркер — полупрозрачное выделение",
                    "Highlighter — translucent highlight",
                ),
            ),
            Rectangle => (
                "ic_fluent_rectangle_landscape_24_regular.svg",
                l.text("Прямоугольник", "Rectangle"),
            ),
            Ellipse => (
                "ic_fluent_circle_24_regular.svg",
                l.text("Эллипс", "Ellipse"),
            ),
            Shape => (
                "shape-style.svg",
                l.text("Контур и заливка фигуры", "Shape outline and fill"),
            ),
            Palette => ("color.svg", l.text("Цвет", "Color")),
            Width => (
                "ic_fluent_line_thickness_24_regular.svg",
                l.text("Толщина", "Stroke width"),
            ),
            Dim => (
                "ic_fluent_brightness_high_24_regular.svg",
                l.text("Затемнение", "Dimming"),
            ),
            Camera => (
                "ic_fluent_camera_24_regular.svg",
                l.text(
                    "Сделать снимок экрана (Win+Shift+S)",
                    "Take a screenshot (Win+Shift+S)",
                ),
            ),
        }
    }
    fn secondary(self) -> Option<Action> {
        match self {
            Rectangle | Ellipse => Some(Action::ShapeMenu(self)),
            Dim => Some(Action::ToggleDim),
            _ => None,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Activate(Button),
    ShapeMenu(Button),
    ToggleDim,
    Canvas,
    Dismiss,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ToolbarState {
    pub(crate) tool: Button,
    pub(crate) color: u32,
    pub(crate) width: u8,
    pub(crate) dim_enabled: bool,
    pub(crate) expanded: Option<Button>,
}
impl ToolbarState {
    fn activate(&mut self, b: Button) {
        if matches!(b, Pen | Marker | Rectangle | Ellipse) {
            self.tool = b;
        }
    }
}
#[derive(Clone)]
pub(crate) struct ToolbarItem {
    pub(crate) button: Button,
    pub(crate) name: &'static str,
    pub(crate) focused: bool,
    pub(crate) selected: bool,
    pub(crate) expanded: bool,
    pub(crate) bounds: AutomationBounds,
}
pub(crate) struct Toolbar {
    language: Language,
    state: ToolbarState,
    client_size: AutomationClientSize,
    publish: Box<dyn Fn(Vec<ToolbarItem>)>,
    dispatch: Box<dyn Fn(Action, InputSource)>,
    focus: [FocusHandle; 9],
    bounds: [AutomationBounds; 9],
}
impl Toolbar {
    pub(crate) fn new(
        language: Language,
        state: ToolbarState,
        client_size: AutomationClientSize,
        publish: impl Fn(Vec<ToolbarItem>) + 'static,
        dispatch: impl Fn(Action, InputSource) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            language,
            state,
            client_size,
            publish: Box::new(publish),
            dispatch: Box::new(dispatch),
            focus: std::array::from_fn(|_| cx.focus_handle()),
            bounds: Default::default(),
        }
    }
    pub(crate) fn set_state(&mut self, state: ToolbarState, cx: &mut Context<Self>) {
        if self.state != state {
            self.state = state;
            cx.notify();
        }
    }
    pub(crate) fn focus_command(&self, b: Button, w: &mut Window) {
        w.focus(&self.focus[b as usize]);
        self.publish(w);
    }
    fn publish(&self, w: &Window) {
        (self.publish)(
            ROW.iter()
                .enumerate()
                .map(|(i, &button)| ToolbarItem {
                    button,
                    name: button.spec(self.language).1,
                    focused: self.focus[i].is_focused(w),
                    expanded: self.state.expanded == Some(button),
                    selected: self.state.tool == button,
                    bounds: self.bounds[i].clone(),
                })
                .collect(),
        );
    }
    fn invoke(&mut self, a: Action, source: InputSource, cx: &mut Context<Self>) {
        if let Action::Activate(b) = a {
            self.state.activate(b);
        }
        cx.notify();
        (self.dispatch)(a, source);
    }
}
struct Hint(&'static str, u32, u32);
impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded(px(4.))
            .p(px(6.))
            .bg(rgb(self.1))
            .text_color(rgb(self.2))
            .child(self.0)
    }
}
impl Render for Toolbar {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.publish(w);
        let dark = matches!(
            w.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let hc = cx.try_global::<Contrast>().copied();
        let [surface, text, edge, hover, pressed, picked, accent] = if dark {
            [
                0x2b2b2b, 0xf5f5f5, 0x494949, 0x3b3b3b, 0x454545, 0x163a56, 0x79bcff,
            ]
        } else {
            [
                0xffffff, 0x1b1b1b, 0xdbdbdb, 0xededed, 0xe0e0e0, 0xe1effd, 0x005a9e,
            ]
        };
        let (surface, text, edge, picked, accent) = hc
            .map_or((surface, text, edge, picked, accent), |c| {
                (c.surface, c.text, c.text, c.selection, c.selection_text)
            });
        let mut row = div()
            .id("markup-toolbar")
            .flex()
            .items_center()
            .justify_center()
            .gap(px(4.))
            .size_full()
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(edge))
            .bg(rgb(surface))
            .on_key_down(cx.listener(|v, e: &gpui::KeyDownEvent, w, cx| {
                let m = e.keystroke.modifiers;
                if m.control || m.alt || m.platform {
                    return;
                }
                let Some(i) = v.focus.iter().position(|f| f.is_focused(w)) else {
                    return;
                };
                let b = ROW[i];
                match e.keystroke.key.as_str() {
                    "f10" if m.shift && matches!(b, Rectangle | Ellipse) => {
                        v.invoke(Action::ShapeMenu(b), InputSource::Keyboard, cx)
                    }
                    "tab" | "left" | "right" => {
                        let back =
                            e.keystroke.key == "left" || (e.keystroke.key == "tab" && m.shift);
                        v.focus_command(ROW[(i + if back { 8 } else { 1 }) % 9], w);
                        cx.notify();
                    }
                    _ if m.shift => return,
                    "enter" | "space" => {
                        if !e.is_held {
                            v.invoke(Action::Activate(b), InputSource::Keyboard, cx);
                        }
                    }
                    "escape" => v.invoke(Action::Dismiss, InputSource::Keyboard, cx),
                    "f6" => v.invoke(Action::Canvas, InputSource::Keyboard, cx),
                    _ => return,
                };
                w.prevent_default();
                cx.stop_propagation();
            }));
        for (i, b) in ROW.into_iter().enumerate() {
            let (icon, name) = b.spec(self.language);
            let selected = self.state.tool == b;
            let expanded = self.state.expanded == Some(b);
            let ink = if selected || expanded { accent } else { text };
            if matches!(b, Shape | Camera) {
                row = row.child(div().flex_none().w(px(1.)).h(px(24.)).bg(rgb(edge)));
            }
            let mut button = div()
                .id(("tool", i))
                .relative()
                .flex_none()
                .size(px(36.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .border_2()
                .border_color(gpui::transparent_black())
                .bg(rgb(if selected || expanded {
                    picked
                } else {
                    surface
                }))
                .track_focus(&self.focus[i])
                .hover(move |s| {
                    if hc.is_some() {
                        s.border_color(rgb(text))
                    } else {
                        s.bg(rgb(hover))
                    }
                })
                .active(move |s| {
                    if hc.is_some() {
                        s.border_color(rgb(text)).border_dashed()
                    } else {
                        s.bg(rgb(pressed))
                    }
                })
                .focus(move |s| s.border_color(rgb(text)))
                .child(automation_geometry(
                    self.bounds[i].clone(),
                    px(2.),
                    self.client_size,
                ))
                .child(svg().path(icon).size(px(24.)).text_color(rgb(ink)))
                .tooltip(move |_, cx| cx.new(|_| Hint(name, surface, text)).into())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |v, _, w, _| {
                        v.focus_command(b, w);
                        w.prevent_default();
                    }),
                )
                .on_click(cx.listener(move |v, e, _, cx| {
                    if matches!(e, gpui::ClickEvent::Mouse(_)) {
                        v.invoke(Action::Activate(b), InputSource::Mouse, cx);
                    }
                }));
            if let Some(a) = b.secondary() {
                button = button.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |v, _, w, cx| {
                        v.focus_command(b, w);
                        v.invoke(a, InputSource::Mouse, cx);
                        w.prevent_default();
                        cx.stop_propagation();
                    }),
                );
            }
            if selected || matches!(b, Palette | Width) {
                let color = if b == Palette { self.state.color } else { ink };
                button = button.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .w(px(14.))
                        .h(px(if b == Width {
                            f32::from(self.state.width.clamp(1, 6))
                        } else {
                            3.
                        }))
                        .rounded(px(2.))
                        .bg(rgb(color)),
                );
            }
            if b == Dim && !self.state.dim_enabled {
                button = button.child(
                    div()
                        .absolute()
                        .text_color(rgb(ink))
                        .text_size(px(28.))
                        .child("╱"),
                );
            }
            row = row.child(button);
        }
        row
    }
}
#[cfg(test)]
#[path = "toolbar_capture_test.rs"]
mod capture_test;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_is_exclusive_and_commands_dont_select() {
        let mut s = ToolbarState {
            tool: Pen,
            width: 3,
            color: 0,
            dim_enabled: true,
            expanded: None,
        };
        for b in [Marker, Rectangle, Ellipse, Pen] {
            s.activate(b);
            assert_eq!(ROW.iter().filter(|&&t| t == s.tool).count(), 1);
            for cmd in [Shape, Palette, Width, Dim, Camera] {
                s.activate(cmd);
                assert_eq!(s.tool, b);
            }
        }
    }
    /// Interactive desktop probe: no tray, hotkey, settings or user content.
    #[test]
    #[ignore = "opens a synthetic GPUI toolbar on the interactive desktop"]
    fn synthetic_toolbar_frame() {
        use std::{cell::Cell, rc::Rc};
        let frames = Rc::new(Cell::new(0));
        let count = frames.clone();
        gpui::Application::new().with_assets(crate::ui::Icons).run(move |cx| {
            cx.open_window(gpui::WindowOptions { titlebar: None, window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::centered(None, gpui::size(px(390.),px(48.)),cx))), ..Default::default() }, move |w,cx| {
                w.on_next_frame(move |w,_| { w.on_next_frame(move |w,cx| {
                    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
                    use windows_sys::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
                    if let RawWindowHandle::Win32(raw) = w.window_handle().unwrap().as_raw() {
                        let h = raw.hwnd.get() as windows_sys::Win32::Foundation::HWND;
                        let scale = w.scale_factor();
                        // Sample only the synthetic window client, never the desktop.
                        unsafe { let dc = GetDC(h); assert!(!dc.is_null());
                            let samples = [24., 64., 104.].map(|x| GetPixel(dc,(x*scale) as i32,(10.*scale) as i32));
                            ReleaseDC(h,dc); eprintln!("synthetic_client_samples={samples:x?}"); }
                    }
                    cx.quit(); }); w.refresh(); });
                cx.new(move |cx| Toolbar::new(Language(false), ToolbarState { tool: Pen, width: 3, color: 0, dim_enabled: true, expanded: None }, |_| None, move |items| { assert_eq!(items.len(),9); count.set(count.get()+1); }, |_,_| {}, cx))
            }).unwrap();
        });
        assert!(frames.get() > 0);
    }
    #[test]
    fn names_and_context_routes() {
        let copy = include_str!("../../docs/design/3.4-r3/copy.md");
        for b in ROW {
            assert!(copy.lines().any(|line| line
                == format!(
                    "| {} | {} |",
                    b.spec(Language(true)).1,
                    b.spec(Language(false)).1
                )));
        }
        assert_eq!(Rectangle.secondary(), Some(Action::ShapeMenu(Rectangle)));
        assert_eq!(Ellipse.secondary(), Some(Action::ShapeMenu(Ellipse)));
        assert_eq!(Dim.secondary(), Some(Action::ToggleDim));
        assert_eq!(Pen.secondary(), None);
    }
}
