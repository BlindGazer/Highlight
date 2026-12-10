//! Keyboard and pointer controls for the two numeric toolbar options.
use super::{settings::Language, toolbar::Button};
use gpui::{Context, FocusHandle, MouseButton, Window, WindowAppearance, div, prelude::*, px, rgb};

#[derive(Clone, Copy)]
pub(crate) enum Event {
    Width(u8),
    Preview(u8),
    Save(u8),
    Close,
    Blur,
}
pub(crate) struct Options {
    button: Button,
    value: u8,
    index: usize,
    dragging: bool,
    focus: FocusHandle,
    lang: Language,
    emit: Box<dyn Fn(Event)>,
}
const WIDTHS: [u8; 3] = [3, 5, 8];
impl Options {
    pub(crate) fn new(
        button: Button,
        value: u8,
        lang: Language,
        emit: impl Fn(Event) + 'static,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(w);
        Self {
            button,
            value,
            index: WIDTHS.iter().position(|&n| n == value).unwrap_or(1),
            dragging: false,
            focus,
            lang,
            emit: Box::new(emit),
        }
    }
    fn slide(&mut self, x: f32, save: bool, cx: &mut Context<Self>) {
        let value = (((x - 12.) / 180.).clamp(0., 1.) * 60.).round() as u8;
        if save || self.value != value {
            self.value = value;
            (self.emit)(if save {
                Event::Save(value)
            } else {
                Event::Preview(value)
            });
            cx.notify();
        }
    }
}
impl Render for Options {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = matches!(
            w.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let (bg, fg, accent) = if dark {
            (0x262626, 0xffffff, 0x87ceff)
        } else {
            (0xffffff, 0x181818, 0x005a9e)
        };
        let mut root = div()
            .id("options")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .p(px(12.))
            .bg(rgb(bg))
            .text_color(rgb(fg))
            .text_size(px(14.))
            .on_key_down(cx.listener(|v, e: &gpui::KeyDownEvent, w, cx| {
                let m = e.keystroke.modifiers;
                if m.control || m.platform || m.alt {
                    return;
                }
                let key = e.keystroke.key.as_str();
                if m.shift && key != "tab" {
                    return;
                }
                match key {
                    "escape" => (v.emit)(Event::Close),
                    "enter" | "space" if !e.is_held => (v.emit)(if v.button == Button::Width {
                        Event::Width(WIDTHS[v.index])
                    } else {
                        Event::Close
                    }),
                    "left" | "right" | "tab" if v.button == Button::Width => {
                        v.index = (v.index + if key == "left" || m.shift { 2 } else { 1 }) % 3;
                        cx.notify()
                    }
                    "left" | "right" if v.button == Button::Dim => {
                        v.value = if key == "left" {
                            v.value.saturating_sub(1)
                        } else {
                            (v.value + 1).min(60)
                        };
                        (v.emit)(Event::Save(v.value));
                        cx.notify()
                    }
                    _ => return,
                };
                w.prevent_default();
                cx.stop_propagation();
            }));
        if self.button == Button::Width {
            let mut row = div().flex().gap(px(4.));
            for (i, n) in WIDTHS.into_iter().enumerate() {
                row = row.child(
                    div()
                        .id(("width", i))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(4.))
                        .w(px(54.))
                        .h(px(44.))
                        .rounded(px(4.))
                        .border_2()
                        .border_color(rgb(if i == self.index { accent } else { bg }))
                        .text_color(rgb(if self.value == n { accent } else { fg }))
                        .child(format!("{n} {}", self.lang.text("пкс", "px")))
                        .child(div().w(px(24.)).h(px(n.into())).bg(rgb(if self.value == n {
                            accent
                        } else {
                            fg
                        })))
                        .on_click(cx.listener(move |v, _, _, _| (v.emit)(Event::Width(n)))),
                );
            }
            root.child(self.lang.text("Толщина", "Stroke width"))
                .child(row)
        } else {
            root = root
                .on_mouse_move(cx.listener(|v, e: &gpui::MouseMoveEvent, _, cx| {
                    if v.dragging && e.pressed_button == Some(MouseButton::Left) {
                        v.slide(e.position.x.into(), false, cx)
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|v, e: &gpui::MouseUpEvent, _, cx| {
                        if v.dragging {
                            v.dragging = false;
                            v.slide(e.position.x.into(), true, cx)
                        }
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|v, e: &gpui::MouseUpEvent, _, cx| {
                        if v.dragging {
                            v.dragging = false;
                            v.slide(e.position.x.into(), true, cx)
                        }
                    }),
                );
            root.child(format!(
                "{}: {}%",
                self.lang.text("Затемнение", "Dimming"),
                self.value
            ))
            .child(
                div()
                    .relative()
                    .w(px(180.))
                    .h(px(32.))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|v, e: &gpui::MouseDownEvent, _, cx| {
                            v.dragging = true;
                            v.slide(e.position.x.into(), false, cx)
                        }),
                    )
                    .child(div().absolute().top(px(15.)).w_full().h(px(2.)).bg(rgb(fg)))
                    .child(
                        div()
                            .absolute()
                            .top(px(9.))
                            .left(px(self.value as f32 * 3. - 6.))
                            .size(px(14.))
                            .rounded_full()
                            .bg(rgb(accent)),
                    ),
            )
        }
    }
}
