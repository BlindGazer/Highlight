//! GPUI views for the toolbar's color and shape-style commands.
use gpui::{
    Context, FocusHandle, Hsla, Render, Window, WindowAppearance, div, prelude::*, px, rgb, svg,
};

use std::time::Instant;

use super::{automation_geometry::{AutomationBounds, AutomationClientSize, automation_geometry}, menu_motion, settings::Language};
use crate::core::{InkSelection, ShapeContour, ShapeFill, ShapeStyle};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Choice {
    Ink(InkSelection),
    Custom,
    PickRgb,
    Eyedropper,
    Contour(ShapeContour),
    Fill(ShapeFill),
    Dismiss,
    LostActivation,
}

#[derive(Clone, Copy)]
pub(crate) enum Menu {
    Palette(InkSelection),
    Custom,
    Shape(ShapeStyle),
}

const SHAPE: [Choice; 5] = [
    Choice::Contour(ShapeContour::Dashed),
    Choice::Contour(ShapeContour::Solid),
    Choice::Fill(ShapeFill::Translucent),
    Choice::Fill(ShapeFill::Solid),
    Choice::Fill(ShapeFill::None),
];

impl Menu {
    fn actions(self) -> Vec<Choice> {
        match self {
            Self::Palette(_) => InkSelection::SWATCHES
                .into_iter()
                .map(Choice::Ink)
                .chain([Choice::Custom])
                .collect(),
            Self::Custom => vec![Choice::PickRgb, Choice::Eyedropper],
            Self::Shape(_) => SHAPE.to_vec(),
        }
    }

    fn selected(self, action: Choice) -> bool {
        match (self, action) {
            (Self::Palette(current), Choice::Ink(ink)) => current == ink,
            (Self::Shape(style), Choice::Contour(contour)) => style.contour == contour,
            (Self::Shape(style), Choice::Fill(fill)) => style.fill == fill,
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ItemState {
    Command,
    Swatch(bool),
    Contour(bool),
    Fill(bool),
}

impl ItemState {
    fn selection(self) -> Option<bool> {
        match self {
            Self::Command => None,
            Self::Swatch(value) | Self::Contour(value) | Self::Fill(value) => Some(value),
        }
    }

    fn selected(self) -> bool {
        self.selection().unwrap_or(false)
    }
}

#[derive(Clone, Copy)]
struct Item {
    choice: Choice,
    name: &'static str,
    state: ItemState,
}

impl Menu {
    fn scroll_row(self, index: usize) -> usize {
        match self {
            Self::Palette(_) => [0, 0, 0, 0, 0, 2][index],
            Self::Shape(_) => [1, 2, 5, 6, 7][index],
            Self::Custom => index,
        }
    }

    fn items(self, language: Language) -> impl Iterator<Item = Item> {
        self.actions().into_iter().map(move |choice| {
            let selected = self.selected(choice);
            let state = match choice {
                Choice::Ink(_) => ItemState::Swatch(selected),
                Choice::Contour(_) => ItemState::Contour(selected),
                Choice::Fill(_) => ItemState::Fill(selected),
                _ => ItemState::Command,
            };
            Item { choice, name: label(language, choice), state }
        })
    }
}

pub(crate) struct InkAutomationItem {
    pub(crate) choice: Choice,
    pub(crate) name: &'static str,
    pub(crate) selected: Option<bool>,
    pub(crate) focused: bool,
    pub(crate) bounds: AutomationBounds,
}

pub(crate) struct InkMenu {
    menu: Menu,
    language: Language,
    controls: Vec<(FocusHandle, Item)>,
    automation_bounds: Vec<AutomationBounds>,
    automation_client_size: AutomationClientSize,
    publish_automation: Box<dyn Fn(Option<Vec<InkAutomationItem>>)>,
    automation_retired: bool,
    scroll: gpui::ScrollHandle,
    initial_scroll: Option<(usize, FocusHandle)>,
    dispatch: std::rc::Rc<dyn Fn(Choice)>,
    unfocused_keys: Option<gpui::Subscription>,
    entrance: Option<(Option<Instant>, bool)>,
    awaiting_entrance: bool,
    leaving: Option<(Instant, f32, f32)>,
    last_pose: (f32, f32),
}

impl InkMenu {
    pub(crate) fn new(
        menu: Menu,
        animate: bool,
        language: Language,
        automation_client_size: AutomationClientSize,
        publish_automation: impl Fn(Option<Vec<InkAutomationItem>>) + 'static,
        dispatch: impl Fn(Choice) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let controls: Vec<_> = menu
            .items(language)
            .map(|item| (cx.focus_handle(), item))
            .collect();
        let initial = controls
            .iter()
            .position(|(_, item)| item.state.selected())
            .unwrap_or(0);
        let scroll = gpui::ScrollHandle::new();
        let fallback_scroll = scroll.clone();
        let fallback = controls[initial].0.clone();
        let initial_scroll = Some((menu.scroll_row(initial), fallback.clone()));
        window.focus(&fallback);
        let dispatch: std::rc::Rc<dyn Fn(Choice)> = std::rc::Rc::new(dispatch);
        let send = dispatch.clone();
        let handles: Vec<_> = controls.iter().map(|(focus, _)| focus.clone()).collect();
        let id = window.window_handle().window_id();
        // Without logical focus GPUI does not bubble keys through the menu view.
        let unfocused_keys = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle().window_id() != id
                || handles.iter().any(|handle| handle.is_focused(window))
            {
                return;
            }
            let mods = event.keystroke.modifiers;
            if mods.alt || mods.control || mods.platform {
                return;
            }
            match event.keystroke.key.as_str() {
                "left" | "right" | "up" | "down" | "tab" => {
                    window.focus(&fallback);
                    fallback_scroll.scroll_to_item(menu.scroll_row(initial));
                    window.refresh();
                }
                "escape" => send(Choice::Dismiss),
                "enter" | "space" => {},
                _ => return,
            }
            window.prevent_default();
            cx.stop_propagation();
        });
        Self {
            menu,
            language,
            automation_bounds: (0..controls.len()).map(|_| Default::default()).collect(),
            automation_client_size,
            publish_automation: Box::new(publish_automation),
            automation_retired: false,
            controls,
            scroll,
            initial_scroll,
            dispatch,
            unfocused_keys: Some(unfocused_keys),
            entrance: None,
            awaiting_entrance: animate,
            leaving: None,
            last_pose: (0., if animate { 0. } else { 1. }),
        }
    }
}

fn label(language: Language, choice: Choice) -> &'static str {
    let (ru, en) = match choice {
        Choice::Ink(InkSelection::Automatic) => ("Автоматический", "Automatic"),
        Choice::Ink(InkSelection::Carmine) => ("Красный", "Red"),
        Choice::Ink(InkSelection::Amber) => ("Янтарный", "Amber"),
        Choice::Ink(InkSelection::Green) => ("Зелёный", "Green"),
        Choice::Ink(InkSelection::Blue) => ("Синий", "Blue"),
        Choice::Custom | Choice::Ink(InkSelection::Custom(_)) => ("Свой цвет…", "Custom color…"),
        Choice::PickRgb => ("Выбрать RGB…", "Choose RGB…"),
        Choice::Eyedropper => ("Пипетка с экрана", "Screen eyedropper"),
        Choice::Contour(ShapeContour::Dashed) => ("Пунктирный", "Dashed"),
        Choice::Contour(ShapeContour::Solid) => ("Сплошной", "Solid"),
        Choice::Fill(ShapeFill::Translucent) => ("Полупрозрачная", "Translucent"),
        Choice::Fill(ShapeFill::Solid) => ("Сплошная", "Solid"),
        Choice::Fill(ShapeFill::None) => ("Без заливки", "No fill"),
        Choice::Dismiss | Choice::LostActivation => ("Закрыть", "Close"),
    };
    language.text(ru, en)
}

struct NameTooltip(&'static str, Hsla, Hsla);
impl Render for NameTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .bg(self.1)
            .text_color(self.2)
            .px(px(6.))
            .py(px(4.))
            .rounded(px(4.))
            .child(self.0)
    }
}

fn fill_sample(fill: ShapeFill, border: Hsla, accent: Hsla) -> impl IntoElement {
    div()
        .w(px(17.))
        .h(px(13.))
        .flex_none()
        .border_1()
        .border_color(border)
        .rounded(px(2.))
        .flex()
        .justify_center()
        .items_center()
        .overflow_hidden()
        .when(fill == ShapeFill::Solid, |e| e.bg(accent))
        .when(fill == ShapeFill::Translucent, |e| {
            e.child(svg().path("fill-hatch.svg").w(px(15.)).h(px(11.)).text_color(accent))
        })
}

impl InkMenu {
    fn update_automation(&self, window: &Window) {
        let items = (!self.automation_retired && self.last_pose.1 > 0.).then(|| {
            self.controls.iter().zip(&self.automation_bounds).map(|((focus, item), bounds)| InkAutomationItem {
                choice: item.choice,
                name: item.name,
                selected: item.state.selection(),
                focused: focus.is_focused(window),
                bounds: bounds.clone(),
            }).collect()
        });
        (self.publish_automation)(items);
    }

    pub(crate) fn focus_automation_item(&mut self, choice: Choice, window: &mut Window) -> bool {
        if self.automation_retired || self.last_pose.1 <= 0. { return false; }
        let Some(index) = self.controls.iter().position(|(_, item)| item.choice == choice) else { return false; };
        self.focus_item(index, window);
        self.controls[index].0.is_focused(window)
    }

    pub(crate) fn retire_automation(&mut self) {
        self.automation_retired = true;
        (self.publish_automation)(None);
    }

    fn focus_item(&mut self, index: usize, window: &mut Window) {
        self.initial_scroll = None;
        window.focus(&self.controls[index].0);
        self.update_automation(window);
        self.scroll.scroll_to_item(self.menu.scroll_row(index));
        window.refresh();
    }

    pub(crate) fn start_entrance(&mut self, below: bool, cx: &mut Context<Self>) {
        self.awaiting_entrance = false;
        self.entrance = Some((None, below));
        cx.notify();
    }

    pub(crate) fn start_exit(&mut self, cx: &mut Context<Self>) -> bool {
        let (offset, alpha) = self.last_pose;
        if alpha == 0. { return false; }
        self.unfocused_keys = None;
        self.entrance = None;
        self.leaving = Some((Instant::now(), offset, alpha));
        cx.notify();
        true
    }
}

impl Render for InkMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (offset, alpha) = if let Some((start, offset, alpha)) = self.leaving {
            let elapsed = start.elapsed();
            if elapsed < menu_motion::FADE {
                window.on_next_frame(|window, _| window.refresh());
            }
            menu_motion::closing_pose(elapsed, (offset, alpha))
        } else if let Some((start, below)) = &mut self.entrance {
            let elapsed = start.get_or_insert_with(Instant::now).elapsed();
            let pose = menu_motion::opening(elapsed, *below);
            if elapsed < menu_motion::ENTER {
                window.on_next_frame(|window, _| window.refresh());
            } else {
                self.entrance = None;
                // ScrollHandle compares the next layout to the previous viewport.
                // Recheck the focused row once the moving viewport has settled.
                self.initial_scroll = self.controls.iter().enumerate()
                    .find(|(_, (focus, _))| focus.is_focused(window))
                    .map(|(index, (focus, _))| (self.menu.scroll_row(index), focus.clone()));
            }
            pose
        } else {
            (0., if self.awaiting_entrance { 0. } else { 1. })
        };
        self.last_pose = (offset, alpha);
        self.update_automation(window);
        if let Some((row, focus)) = self.initial_scroll.take() {
            let scroll = self.scroll.clone();
            window.on_next_frame(move |window, _| {
                if focus.is_focused(window) {
                    scroll.scroll_to_item(row);
                    window.refresh();
                }
            });
        }
        let dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let [surface, foreground, border, hover, selected] = if dark {
            [0x2b2b2b, 0xf5f5f5, 0x494949, 0x3b3b3b, 0x163a56]
        } else {
            [0xffffff, 0x1b1b1b, 0xdbdbdb, 0xededed, 0xe1effd]
        }
        .map(rgb);
        let contrast = cx.try_global::<super::contrast::Contrast>().copied();
        let (surface, foreground, border, hover, selected, selected_text, accent) = contrast.map_or(
            (surface, foreground, border, hover, selected, foreground, rgb(if dark { 0x79bcff } else { 0x005a9e })),
            |c| (rgb(c.surface), rgb(c.text), rgb(c.text), rgb(c.surface), rgb(c.selection), rgb(c.selection_text), rgb(c.text)),
        );
        let palette = matches!(self.menu, Menu::Palette(_));
        let mut root = div()
            .id("ink-menu")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(8.))
            .bg(surface)
            .text_color(foreground)
            .border_1()
            .border_color(border)
            .rounded(px(8.))
            .text_size(px(13.))
            .font_family("Segoe UI");
        let frame = div().size_full().on_key_down(
                cx.listener(move |view, event: &gpui::KeyDownEvent, window, cx| {
                    let mods = event.keystroke.modifiers;
                    if view.leaving.is_some() || mods.alt || mods.control || mods.platform {
                        return;
                    }
                    let len = view.controls.len();
                    let index = view
                        .controls
                        .iter()
                        .position(|(focus, _)| focus.is_focused(window));
                    let key = event.keystroke.key.as_str();
                    match (key, index) {
                        ("escape", Some(_)) => (view.dispatch)(Choice::Dismiss),
                        ("enter" | "space", Some(index)) if !event.is_held => (view.dispatch)(view.controls[index].1.choice),
                        ("enter" | "space", _) => {},
                        ("left" | "right", Some(index)) if palette && index < 5 => {
                            let step = if key == "left" { 4 } else { 1 };
                            view.focus_item((index + step) % 5, window);
                        }
                        ("up" | "down", Some(index)) if palette => {
                            view.focus_item(if index < 5 { 5 } else { 0 }, window)
                        }
                        ("up" | "down" | "tab", Some(index)) => {
                            let step = if key == "up" || (key == "tab" && mods.shift) {
                                len - 1
                            } else {
                                1
                            };
                            view.focus_item((index + step) % len, window);
                        }
                        _ => return,
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                }),
            );
        let mut swatches = div().flex().flex_none().gap(px(6.));
        for (index, (focus, item)) in self.controls.iter().enumerate() {
            let Item { choice: action, name, state } = *item;
            let picked = state.selected();
            let swatch = matches!(state, ItemState::Swatch(_));
            let row = div()
                .id(("ink-menu-choice", index))
                .track_focus(focus)
                .h(px(32.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(4.))
                .border_1()
                .border_color(surface)
                .when(picked, |e| e.bg(selected).text_color(selected_text))
                .hover(move |e| if contrast.is_none() { e.bg(hover) } else if !swatch { e.underline() } else { e })
                .active(move |e| if contrast.is_some() { e.border_color(foreground).border_dashed() } else { e.bg(selected) })
                .focus(move |e| e.border_color(foreground))
                .child(automation_geometry(self.automation_bounds[index].clone(), px(1.), self.automation_client_size))
                .on_any_mouse_down(cx.listener(move |view, _, window, _| {
                    // Mirror GPUI's default focus before publishing the snapshot.
                    if !view.automation_retired && !window.default_prevented() {
                        window.focus(&view.controls[index].0);
                        window.prevent_default();
                        view.update_automation(window);
                    }
                }))
                .on_click(cx.listener(move |view, event, _, _| {
                     if view.leaving.is_none() && matches!(event, gpui::ClickEvent::Mouse(_)) {
                         (view.dispatch)(action);
                     }
                 }));
            if let Choice::Ink(ink) = action {
                let [r, g, b] = ink.rgb(!dark);
                let sample = rgb(u32::from_be_bytes([0, r, g, b]));
                let check = if matches!(ink, InkSelection::Amber)
                    || ink == InkSelection::Automatic && dark
                {
                    0x111111
                } else {
                    0xffffff
                };
                let hover_group = format!("ink-swatch-{index}");
                let hover_edge = rgb(check);
                swatches = swatches.child(
                    row.group(hover_group.clone()).w(px(32.))
                        .justify_center()
                        .child(
                            div()
                                .size(px(20.))
                                .rounded(px(4.))
                                .when(contrast.is_some(), |e| e.border_1().border_color(sample)
                                    .group_hover(hover_group, move |style| style.border_color(hover_edge).border_dashed()))
                                .bg(sample)
                                .text_color(rgb(check))
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(picked, |e| e.child("✓")),
                        )
                        .tooltip(move |_, cx| {
                            cx.new(|_| NameTooltip(name, surface.into(), foreground.into()))
                                .into()
                        }),
                );
                continue;
            }
            if palette {
                root = root
                    .child(std::mem::replace(&mut swatches, div()))
                    .child(div().h(px(1.)).bg(border));
            }
            if matches!(self.menu, Menu::Shape(_)) && (index == 0 || index == 2) {
                if index == 2 {
                    root = root.child(div().h(px(1.)).bg(border));
                }
                root = root.child(div().text_size(px(11.)).child(if index == 0 {
                    self.language.text("Контур", "Outline")
                } else {
                    self.language.text("Заливка", "Fill")
                }));
            }
            let icon = match action {
                Choice::Custom | Choice::Eyedropper => Some("eyedropper.svg"),
                Choice::PickRgb => Some("color.svg"),
                _ => None,
            };
            root = root.child(
                row.px(px(6.))
                    .children(
                        icon.map(|path| svg().path(path).size(px(24.)).text_color(if picked { selected_text } else { foreground })),
                    )
                    .when(matches!(self.menu, Menu::Shape(_)), |e| {
                        e.child(div().w(px(16.)).child(if picked { "✓" } else { "" }))
                    })
                    .children(match action {
                        Choice::Fill(fill) => {
                             let ink = if picked { selected_text } else { foreground };
                             let fill_ink = if contrast.is_some() { ink } else { accent };
                             Some(fill_sample(fill, ink.into(), fill_ink.into()))
                         }
                        _ => None,
                    })
                    .child(name),
            );
        }
        frame.child(root.relative().top(px(offset)).opacity(alpha))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn palette_labels_match_the_approved_dictionary_in_order() {
        let dictionary = include_str!("../../docs/design/3.4-r3/copy.md");
        let palette_start = "| Палитра | Color palette |";
        let expected = dictionary.lines().skip_while(|line| *line != palette_start).skip(1);
        let menu = Menu::Palette(InkSelection::Automatic);
        let actual: Vec<_> = menu.items(Language(true)).zip(menu.items(Language(false))).map(|(ru, en)| {
            assert_eq!((ru.choice, ru.state), (en.choice, en.state));
            format!("| {} | {} |", ru.name, en.name)
        }).collect();
        assert_eq!(actual.len(), 6);
        assert!(actual.iter().map(String::as_str).eq(expected.take(6)));
    }

    #[test]
    fn custom_rgb_never_selects_a_preset_and_shape_has_two_independent_checks() {
        let palette = Menu::Palette(InkSelection::Custom(InkSelection::Amber.rgb(true)));
        let palette: Vec<_> = palette.items(Language(false)).collect();
        assert_eq!(palette[2].choice, Choice::Ink(InkSelection::Amber));
        assert!(palette[..5].iter().all(|item| item.state == ItemState::Swatch(false)));
        assert_eq!(palette[5].state, ItemState::Command);
        assert_eq!(palette[5].state.selection(), None);
        assert_eq!(palette[2].state.selection(), Some(false));
        let shape: Vec<_> = Menu::Shape(ShapeStyle::default()).items(Language(false))
            .map(|item| item.state).collect();
        assert_eq!(shape, [ItemState::Contour(true), ItemState::Contour(false),
            ItemState::Fill(true), ItemState::Fill(false), ItemState::Fill(false)]);
    }
}
