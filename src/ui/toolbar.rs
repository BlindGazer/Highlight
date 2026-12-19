//! The single markup command row. Window and popup ownership stay with the host.
use super::{
    automation_geometry::{AutomationBounds, AutomationClientSize, automation_geometry},
    contrast::Contrast,
    settings::Language,
    toolbar_layout::{FULL_ROW as ROW, REGULAR_BUTTON as BUTTON_SIDE, RowCommand, ToolbarLayout},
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
    More,
}
use Button::*;
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum InputSource {
    Keyboard,
    Mouse,
}
const GAP: i32 = 4;
const PADDING: i32 = 4;
const BORDER: i32 = 1;
const DIVIDER_WIDTH: i32 = 1;
const DIVIDER_MARGIN: i32 = 2;
const ROW_ITEMS: i32 = ROW.len() as i32 + 2;
pub(crate) const TOOLBAR_WIDTH: i32 = ROW.len() as i32 * BUTTON_SIDE
    + 2 * (DIVIDER_WIDTH + 2 * DIVIDER_MARGIN)
    + (ROW_ITEMS - 1) * GAP
    + 2 * (PADDING + BORDER);
pub(crate) const TOOLBAR_HEIGHT: i32 = BUTTON_SIDE + 2 * (PADDING + BORDER);
impl Button {
    pub(crate) fn spec(self, l: Language) -> (&'static str, &'static str) {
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
            More => ("toolbar-more.svg", l.text("Ещё", "More")),
            Camera => (
                "ic_fluent_camera_24_regular.svg",
                l.text("Сохранить снимок экрана", "Save screenshot"),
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
    pub(crate) hover_hint: Option<fn(Button, bool, &mut gpui::App)>,
    pub(crate) keyboard_hint: Option<fn(Button, &mut gpui::App)>,
    focus: [FocusHandle; 10],
    bounds: [AutomationBounds; 10],
    hidden_focus: Option<Button>,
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
            hover_hint: None,
            keyboard_hint: None,
            focus: std::array::from_fn(|_| cx.focus_handle()),
            bounds: Default::default(),
            hidden_focus: None,
        }
    }
    pub(crate) fn set_state(&mut self, state: ToolbarState, cx: &mut Context<Self>) {
        if self.state != state {
            self.state = state;
            cx.notify();
        }
    }
    #[cfg(test)]
    pub(crate) fn color_sample(&self) -> u32 {
        match tool_face(Palette, self.state) {
            ToolFace::Color(color) => color,
            _ => unreachable!(),
        }
    }

    fn layout(&self, w: &Window) -> ToolbarLayout {
        let scale = w.scale_factor();
        let width = (f32::from(w.viewport_size().width) * scale).round() as i32;
        let dpi = (96. * scale).round() as u32;
        ToolbarLayout::for_width(width, dpi, self.state.tool)
            .unwrap_or_else(|| ToolbarLayout::minimum(self.state.tool))
    }

    pub(crate) fn overflow(&self, w: &Window) -> Vec<Button> {
        self.layout(w).overflow
    }

    pub(crate) fn focus_command(&mut self, b: Button, w: &mut Window) -> Button {
        let layout = self.layout(w);
        let target = if layout.buttons().any(|button| button == b) { b }
            else if layout.overflow.contains(&b) { More }
            else { self.state.tool };
        self.hidden_focus = (target == More && b != More).then_some(b);
        w.focus(&self.focus[target as usize]);
        self.publish(w, &layout);
        target
    }
    fn publish(&self, w: &Window, layout: &ToolbarLayout) {
        (self.publish)(
            layout.buttons()
                .map(|button| {
                    let i = button as usize;
                    ToolbarItem {
                    button,
                    name: button.spec(self.language).1,
                    focused: self.focus[i].is_focused(w),
                    expanded: self.state.expanded == Some(button),
                    selected: self.state.tool == button,
                    bounds: self.bounds[i].clone(),
                    }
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
pub(crate) struct Hint(pub(crate) &'static str);
impl Hint {
    const FONT: &'static str = "Segoe UI";
    const FONT_SIZE: f32 = 12.;
    const LINE_HEIGHT: f32 = 16.;
    const PAD_X: f32 = 10.;
    const PAD_Y: f32 = 6.;

    pub(crate) fn size(&self, window: &Window) -> (i32, i32) {
        let run = gpui::TextRun {
            len: self.0.len(), font: gpui::font(Self::FONT), color: rgb(0).into(),
            background_color: None, underline: None, strikethrough: None,
        };
        let line = window.text_system().shape_line(self.0.into(), px(Self::FONT_SIZE), &[run], None);
        ((f32::from(line.width).ceil() + 2. * (Self::PAD_X + 1.)) as i32,
            (Self::LINE_HEIGHT + 2. * (Self::PAD_Y + 1.)) as i32)
    }
}
impl Render for Hint {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = matches!(w.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
        let (surface, text, edge) = cx.try_global::<Contrast>().map(|c| (c.surface, c.text, c.text)).unwrap_or(if dark { (0x2b2b2b, 0xf5f5f5, 0x494949) } else { (0xffffff, 0x1b1b1b, 0xdbdbdb) });
        div().size_full().flex().items_center().justify_center().border_1().border_color(rgb(edge))
            .rounded(px(5.)).px(px(Self::PAD_X)).py(px(Self::PAD_Y)).font_family(Self::FONT)
            .text_size(px(Self::FONT_SIZE)).line_height(px(Self::LINE_HEIGHT)).whitespace_nowrap()
            .bg(rgb(surface)).text_color(rgb(text)).child(self.0)
    }
}
#[derive(Debug, PartialEq, Eq)]
enum ToolFace {
    Icon,
    Color(u32),
    Stroke(u8),
}

fn tool_face(button: Button, state: ToolbarState) -> ToolFace {
    match button {
        Palette => ToolFace::Color(state.color),
        Width => ToolFace::Stroke(state.width),
        _ => ToolFace::Icon,
    }
}

fn selection_underline(button: Button, selected: bool) -> Option<u8> {
    (selected && matches!(button, Pen | Marker | Rectangle | Ellipse)).then_some(2)
}

struct ToolbarColors {
    surface: u32,
    text: u32,
    pressed: u32,
    picked: u32,
    accent: u32,
    high_contrast: bool,
}

impl ToolbarColors {
    fn new(dark: bool, contrast: Option<Contrast>) -> Self {
        let (surface, text, pressed, picked, accent) = if let Some(c) = contrast {
            (c.surface, c.text, c.surface, c.selection, c.selection_text)
        } else if dark {
            (0x2b2b2b, 0xf5f5f5, 0x454545, 0x163a56, 0x79bcff)
        } else {
            (0xffffff, 0x1b1b1b, 0xe0e0e0, 0xe1effd, 0x005a9e)
        };
        Self { surface, text, pressed, picked, accent, high_contrast: contrast.is_some() }
    }

    fn button(&self, button: Button, selected: bool, expanded: bool) -> (u32, u32) {
        if self.high_contrast && (selected || expanded) {
            return (self.picked, self.accent);
        }
        // Opening a figure's context menu doesn't select it. The underline
        // still belongs to the drawing tool, even when it is also the anchor.
        let bg = if expanded { self.pressed } else if selected { self.picked } else { self.surface };
        let ink = if button == Camera && !self.high_contrast { self.accent } else { self.text };
        (bg, ink)
    }
}

pub(super) fn selected_hover(dark: bool) -> u32 {
    // r3: mix the selected background with 8% foreground in sRGB.
    if dark { 0x284963 } else { 0xd1deeb }
}

pub(super) fn command_icon(path: &'static str, muted: bool, color: gpui::Rgba, surface: gpui::Rgba) -> gpui::Div {
    div().relative().size(px(24.)).flex_none()
        .child(svg().path(path).size_full().text_color(color))
        .when(muted, |slot| {
            // Same 45° slash and 1-DIP separator on the row and in overflow.
            let slash = || svg().path("dim-slash.svg").absolute().size_full();
            let offset = px(std::f32::consts::FRAC_1_SQRT_2);
            slot.child(slash().left(-offset).top(offset).text_color(surface))
                .child(slash().left(px(0.)).top(px(0.)).text_color(color))
        })
}

fn focus_border_color(dark: bool, contrast: Option<Contrast>) -> u32 {
    contrast.map_or(if dark { 0xffffff } else { 0x111111 }, |colors| colors.text)
}

fn hover_border_color(focused: bool, high_contrast: bool, text: u32) -> Option<u32> {
    // GPUI refines hover after focus. Do not paint over the focus ring.
    (!focused && high_contrast).then_some(text)
}

impl Render for Toolbar {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layout = self.layout(w);
        if let Some(focused) = ROW.into_iter().chain([More]).find(|b| self.focus[*b as usize].is_focused(w)) {
            let target = if focused == More {
                self.hidden_focus.filter(|b| layout.buttons().any(|visible| visible == *b))
                    .or_else(|| (!layout.buttons().any(|b| b == More)).then_some(Shape))
            } else {
                (!layout.buttons().any(|b| b == focused)).then_some(focused)
            };
            if let Some(target) = target { self.focus_command(target, w); }
        }
        self.publish(w, &layout);
        let button_side = layout.button_side;
        let dark = matches!(
            w.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let hc = cx.try_global::<Contrast>().copied();
        let focus_border = focus_border_color(dark, hc);
        let colors = ToolbarColors::new(dark, hc);
        let ToolbarColors { surface, text, pressed, .. } = colors;
        let edge = hc.map_or(if dark { 0x494949 } else { 0xdbdbdb }, |c| c.text);
        let hover = if dark { 0x3b3b3b } else { 0xededed };
        let mut row = div()
            .id("markup-toolbar")
            .flex()
            .items_center()
            .justify_center()
            .gap(px(GAP as f32))
            .p(px(PADDING as f32))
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
                let buttons: Vec<_> = v.layout(w).buttons().collect();
                let Some(i) = buttons.iter().position(|b| v.focus[*b as usize].is_focused(w)) else {
                    return;
                };
                let b = buttons[i];
                match e.keystroke.key.as_str() {
                    "f10" if m.shift && matches!(b, Rectangle | Ellipse) => {
                        v.invoke(Action::ShapeMenu(b), InputSource::Keyboard, cx)
                    }
                    "tab" | "left" | "right" => {
                        let back =
                            e.keystroke.key == "left" || (e.keystroke.key == "tab" && m.shift);
                        let target = buttons[(i + if back { buttons.len() - 1 } else { 1 }) % buttons.len()];
                        v.focus_command(target, w);
                        if let Some(hint) = v.keyboard_hint { hint(target, cx); }
                        cx.notify();
                    }
                    _ if m.shift => return,
                    "enter" | "space" => {
                        if !e.is_held {
                            v.invoke(Action::Activate(b), InputSource::Keyboard, cx);
                        }
                    }
                    "escape" => {
                        if !e.is_held { v.invoke(Action::Dismiss, InputSource::Keyboard, cx); }
                    }
                    "f6" => v.invoke(Action::Canvas, InputSource::Keyboard, cx),
                    _ => return,
                };
                w.prevent_default();
                cx.stop_propagation();
            }));
        for command in layout.row {
            let b = match command {
                RowCommand::Tool(button) => button,
                RowCommand::More => More,
                RowCommand::Divider => {
                    row = row.child(div().flex_none().mx(px(DIVIDER_MARGIN as f32))
                        .w(px(DIVIDER_WIDTH as f32)).h(px(20.)).bg(rgb(edge)));
                    continue;
                }
            };
            let i = b as usize;
            let (icon, _) = b.spec(self.language);
            let hover_hint = self.hover_hint;
            let selected = self.state.tool == b;
            let expanded = self.state.expanded == Some(b);
            let hover_border = hover_border_color(self.focus[i].is_focused(w), hc.is_some(), text);
            let (background, ink) = colors.button(b, selected, expanded);
            let mut button = div()
                .id(("tool", i))
                .relative()
                .flex_none()
                .size(px(button_side as f32))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .border_2()
                .border_color(gpui::transparent_black())
                .bg(rgb(background))
                .track_focus(&self.focus[i])
                .hover(move |s| {
                    if let Some(color) = hover_border {
                        s.border_color(rgb(color))
                    } else if !expanded && hc.is_none() {
                        s.bg(rgb(if selected { selected_hover(dark) } else { hover }))
                    } else {
                        s
                    }
                })
                .active(move |s| {
                    if hc.is_some() {
                        s.border_color(rgb(text)).border_dashed()
                    } else {
                        s.bg(rgb(pressed))
                    }
                })
                .focus(move |s| s.border_color(rgb(focus_border)))
                .child(automation_geometry(
                    self.bounds[i].clone(),
                    px(2.),
                    self.client_size,
                ))
                .child(div().size(px(24.)).flex().items_center().justify_center().child(
                    match tool_face(b, self.state) {
                        ToolFace::Icon => command_icon(icon, b == Dim && !self.state.dim_enabled,
                            rgb(ink), rgb(surface)).into_any_element(),
                        ToolFace::Color(color) => div().size(px(20.)).rounded(px(4.))
                            .border_1().border_color(rgb(if hc.is_some() { text } else if dark { 0xbababa } else { 0x515151 }))
                            .bg(rgb(color)).into_any_element(),
                        ToolFace::Stroke(width) => div().w(px(20.)).h(px(f32::from(width)))
                            .rounded_full().bg(rgb(text)).into_any_element(),
                    },
                ))
                .on_hover(move |over, _, cx| {
                    if let Some(show) = hover_hint { show(b, *over, cx); }
                })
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
            if let Some(height) = selection_underline(b, selected) {
                button = button.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .w(px(14.))
                        .h(px(f32::from(height)))
                        .rounded(px(2.))
                        .bg(rgb(colors.accent)),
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
    fn camera_uses_accent_without_being_selected_except_in_high_contrast() {
        assert_eq!(ToolbarColors::new(false, None).button(Camera, false, false).1, 0x005a9e);
        assert_eq!(ToolbarColors::new(true, None).button(Camera, false, false).1, 0x79bcff);
        assert_eq!(ToolbarColors::new(true, None).button(Pen, false, false).1, 0xf5f5f5);
    }

    #[test]
    fn expanded_more_is_pressed_not_selected_in_both_themes() {
        for (dark, surface, text, pressed, picked, accent) in [
            (false, 0xffffff, 0x1b1b1b, 0xe0e0e0, 0xe1effd, 0x005a9e),
            (true, 0x2b2b2b, 0xf5f5f5, 0x454545, 0x163a56, 0x79bcff),
        ] {
            let colors = ToolbarColors::new(dark, None);
            for anchor in [Shape, Palette, Width, Dim, More, Rectangle, Ellipse] {
                assert_eq!(colors.button(anchor, false, true), (pressed, text));
                assert_eq!(colors.button(anchor, false, false), (surface, text));
                assert_eq!(selection_underline(anchor, false), None);
            }
            for tool in [Pen, Marker, Rectangle, Ellipse] {
                assert_eq!(colors.button(tool, true, false), (picked, text));
                if matches!(tool, Rectangle | Ellipse) {
                    assert_eq!(colors.button(tool, true, true), (pressed, text));
                }
                assert_eq!(selection_underline(tool, true), Some(2));
            }
            assert_eq!(colors.accent, accent);
            assert_eq!(colors.button(Camera, false, false), (surface, accent));
            let mix = |shift: u32| (((picked >> shift & 255) * 92 + (text >> shift & 255) * 8 + 50) / 100) << shift;
            assert_eq!(selected_hover(dark), mix(16) | mix(8) | mix(0));
        }
    }

    #[test]
    fn focus_border_uses_approved_theme_tokens_or_system_text() {
        assert_eq!(focus_border_color(false, None), 0x111111);
        assert_eq!(focus_border_color(true, None), 0xffffff);
        let contrast = Contrast {
            surface: 0x000000,
            text: 0xffff00,
            selection: 0x204080,
            selection_text: 0x000000,
            disabled: 0x808080,
        };
        for dark in [false, true] {
            assert_eq!(focus_border_color(dark, Some(contrast)), contrast.text);
            let colors = ToolbarColors::new(dark, Some(contrast));
            assert_eq!(colors.button(More, false, true), (contrast.selection, contrast.selection_text));
            assert_eq!(colors.button(Pen, true, false), (contrast.selection, contrast.selection_text));
            assert_eq!(colors.button(Camera, false, false), (contrast.surface, contrast.text));
        }
    }

    #[test]
    fn hover_does_not_override_keyboard_focus_border() {
        let text = 0x1b1b1b;
        for high_contrast in [false, true] {
            assert_eq!(hover_border_color(true, high_contrast, text), None);
            assert_eq!(hover_border_color(false, high_contrast, text), high_contrast.then_some(text));
        }
    }

    #[test]
    fn selection_underline_belongs_only_to_the_active_drawing_tool() {
        let reference = include_str!("../../docs/design/index.html")
            .split_once(".selected.tool::after{").unwrap().1
            .split_once('}').unwrap().0;
        assert!(reference.split(';').any(|rule| rule == "height:2px"));
        for button in [Pen, Marker, Rectangle, Ellipse] {
            assert_eq!(selection_underline(button, true), Some(2));
            assert_eq!(selection_underline(button, false), None);
        }
        for button in [Shape, Palette, Width, Dim, Camera] {
            assert_eq!(selection_underline(button, false), None);
            assert_eq!(selection_underline(button, true), None);
        }
    }

    #[test]
    fn parameter_faces_replace_icons_and_follow_current_values() {
        let mut state = ToolbarState {
            tool: Pen, width: 2, color: 0x393939, dim_enabled: true, expanded: None,
        };
        for (color, width) in [(0x393939, 2), (0xca3538, 4), (0xfedcba, 8)] {
            state.color = color;
            state.width = width;
            assert_eq!(tool_face(Palette, state), ToolFace::Color(color));
            assert_eq!(tool_face(Width, state), ToolFace::Stroke(width));
            assert_eq!(tool_face(Pen, state), ToolFace::Icon);
        }
    }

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
        let copy = include_str!("../../docs/design/copy.md");
        assert_eq!(&ROW[4..6], &[Shape, Palette]);
        for language in [Language(true), Language(false)] {
            assert_eq!(Shape.spec(language).0, "shape-style.svg");
            assert_eq!(Palette.spec(language).0, "color.svg");
        }
        for b in ROW.into_iter().filter(|b| *b != Camera) {
            assert!(copy.lines().any(|line| line
                == format!(
                    "| {} | {} |",
                    b.spec(Language(true)).1,
                    b.spec(Language(false)).1
                )));
        }
        assert_eq!(Camera.spec(Language(true)).1, "Сохранить снимок экрана");
        assert_eq!(Camera.spec(Language(false)).1, "Save screenshot");
        assert_eq!(Rectangle.secondary(), Some(Action::ShapeMenu(Rectangle)));
        assert_eq!(Ellipse.secondary(), Some(Action::ShapeMenu(Ellipse)));
        assert_eq!(Dim.secondary(), Some(Action::ToggleDim));
        assert_eq!(Pen.secondary(), None);
    }
}
