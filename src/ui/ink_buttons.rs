//! The two GPUI commands added to the annotation toolbar in 3.4.
use super::{automation_geometry::{AutomationBounds, AutomationClientSize, automation_geometry}, settings::Language};
use gpui::{
    Context, FocusHandle, Hsla, Render, Window, WindowAppearance, div, prelude::*, px, rgb, svg,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Command {
    Shape,
    Palette,
    Leave { backwards: bool },
    LeaveCanvas,
    Dismiss,
}

#[derive(Clone, Copy)]
struct ButtonSpec {
    command: Command,
    icon: &'static str,
    name: &'static str,
}

fn button_specs(language: Language) -> [ButtonSpec; 2] {
    [
        ButtonSpec {
            command: Command::Shape,
            icon: "shape-style.svg",
            name: language.text("Контур и заливка фигуры", "Shape outline and fill"),
        },
        ButtonSpec {
            command: Command::Palette,
            icon: "color.svg",
            name: language.text("Цвет", "Color"),
        },
    ]
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum InputSource {
    Keyboard,
    Mouse,
}

#[derive(Clone)]
pub(crate) struct InkButtonItem {
    pub(crate) command: Command,
    pub(crate) name: &'static str,
    pub(crate) focused: bool,
    pub(crate) expanded: bool,
    pub(crate) bounds: AutomationBounds,
}

pub(crate) struct InkButtons {
    language: Language,
    bounds: [AutomationBounds; 2],
    client_size: AutomationClientSize,
    publish: Box<dyn Fn([InkButtonItem; 2])>,
    focus: [FocusHandle; 2],
    dispatch: Box<dyn Fn(Command, InputSource)>,
    expanded: Option<Command>,
}

impl InkButtons {
    pub(crate) fn new(
        language: Language,
        client_size: AutomationClientSize,
        publish: impl Fn([InkButtonItem; 2]) + 'static,
        dispatch: impl Fn(Command, InputSource) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            language,
            bounds: Default::default(),
            client_size,
            publish: Box::new(publish),
            focus: [cx.focus_handle(), cx.focus_handle()],
            dispatch: Box::new(dispatch),
            expanded: None,
        }
    }

    fn publish_automation(&self, window: &Window) {
        let specs = button_specs(self.language);
        (self.publish)(std::array::from_fn(|i| InkButtonItem {
            command: specs[i].command,
            name: specs[i].name,
            focused: self.focus[i].is_focused(window),
            expanded: self.expanded == Some(specs[i].command),
            bounds: self.bounds[i].clone(),
        }));
    }

    pub(crate) fn focus_command(&self, command: Command, window: &mut Window) {
        if let Some(index) = button_specs(self.language).iter().position(|spec| spec.command == command) {
            window.focus(&self.focus[index]);
            self.publish_automation(window);
        }
    }

    pub(crate) fn set_expanded(&mut self, command: Option<Command>, cx: &mut Context<Self>) {
        self.expanded = command;
        cx.notify();
    }
}

#[cfg(test)]
#[test]
fn commands_and_icons_stay_in_order_in_both_languages() {
    let [shape_ru, palette_ru] = button_specs(Language(true));
    let [shape_en, palette_en] = button_specs(Language(false));
    assert_eq!((shape_ru.command, shape_en.command), (Command::Shape, Command::Shape));
    assert_eq!((palette_ru.command, palette_en.command), (Command::Palette, Command::Palette));
    assert_eq!((shape_ru.icon, shape_en.icon), ("shape-style.svg", "shape-style.svg"));
    assert_eq!((palette_ru.icon, palette_en.icon), ("color.svg", "color.svg"));
    let dictionary = include_str!("../../docs/design/3.4-r3/copy.md");
    for (ru, en, approved) in [
        (shape_ru, shape_en, "| Контур и заливка фигуры | Shape outline and fill |"),
        (palette_ru, palette_en, "| Цвет | Color |"),
    ] {
        assert_eq!(format!("| {} | {} |", ru.name, en.name), approved);
        assert!(dictionary.lines().any(|line| line == approved));
    }
}

struct Tooltip(&'static str, Hsla, Hsla);
impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .p(px(6.))
            .rounded(px(4.))
            .bg(self.1)
            .text_color(self.2)
            .child(self.0)
    }
}

impl Render for InkButtons {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let [surface, text, hover, pressed, expanded] = if dark {
            [0x2b2b2b, 0xf5f5f5, 0x3b3b3b, 0x454545, 0x163a56]
        } else {
            [0xffffff, 0x1b1b1b, 0xededed, 0xe0e0e0, 0xe1effd]
        }
        .map(rgb);
        let contrast = cx.try_global::<super::contrast::Contrast>().copied();
        let (surface, text, hover, pressed, expanded, expanded_ink) = contrast.map_or(
            (surface, text, hover, pressed, expanded, text),
            |c| (rgb(c.surface), rgb(c.text), rgb(c.surface), rgb(c.selection), rgb(c.selection), rgb(c.selection_text)),
        );
        let button_size = window.viewport_size().height.min(px(36.));
        let icon_size = button_size * (24. / 36.);
        let specs = button_specs(self.language);
        self.publish_automation(window);
        div()
            .id("ink-buttons")
            .flex()
            .size_full()
            .justify_between()
            .items_center()
            .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, window, cx| {
                let mods = event.keystroke.modifiers;
                if mods.alt || mods.control || mods.platform {
                    return;
                }
                let Some(index) = view.focus.iter().position(|handle| handle.is_focused(window)) else {
                    return;
                };
                let command = button_specs(view.language)[index].command;
                let palette = command == Command::Palette;
                match event.keystroke.key.as_str() {
                    "left" => view.focus_command(Command::Shape, window),
                    "right" => view.focus_command(Command::Palette, window),
                    "tab" if palette != mods.shift => (view.dispatch)(Command::Leave {
                        backwards: mods.shift,
                    }, InputSource::Keyboard),
                    "tab" => view.focus_command(
                        if palette {
                            Command::Shape
                        } else {
                            Command::Palette
                        },
                        window,
                    ),
                    "enter" | "space" if !event.is_held => (view.dispatch)(command, InputSource::Keyboard),
                    "enter" | "space" => {},
                    "f6" => (view.dispatch)(Command::LeaveCanvas, InputSource::Keyboard),
                    "escape" => (view.dispatch)(Command::Dismiss, InputSource::Keyboard),
                    _ => return,
                }
                window.prevent_default();
                cx.stop_propagation();
            }))
            .children(
                specs
                    .into_iter()
                    .enumerate()
                    .map(|(index, ButtonSpec { command, icon, name: label })| {
                        div()
                            .id(("ink-command", index))
                            .track_focus(&self.focus[index])
                            .size(button_size)
                            .flex_none()
                            .flex()
                            .justify_center()
                            .items_center()
                            .bg(surface)
                            .border_2()
                            .border_color(surface)
                            .rounded(px(4.))
                            .text_color(text)
                            .hover(move |e| if contrast.is_some() { e.border_color(text) } else { e.bg(hover) })
                            .active(move |e| if contrast.is_some() { e.border_color(text).border_dashed() } else { e.bg(pressed) })
                            .when(self.expanded == Some(command), |e| e.bg(expanded).text_color(expanded_ink))
                            .focus(move |e| if contrast.is_some() { e.border_color(text).border_dashed() } else { e.border_color(text) })
                            .child(automation_geometry(self.bounds[index].clone(), px(2.), self.client_size))
                            .child(svg().path(icon).size(icon_size).text_color(if self.expanded == Some(command) { expanded_ink } else { text }))
                            .tooltip(move |_, cx| {
                                cx.new(|_| Tooltip(label, surface.into(), text.into()))
                                    .into()
                            })
                            .on_any_mouse_down(cx.listener(move |view, _, window, _| {
                                if !window.default_prevented() {
                                    view.focus_command(command, window);
                                    window.prevent_default();
                                }
                            }))
                            .on_click(cx.listener(move |view, event, _, _| {
                                if matches!(event, gpui::ClickEvent::Mouse(_)) {
                                    (view.dispatch)(command, InputSource::Mouse);
                                }
                            }))
                    }),
            )
    }
}
