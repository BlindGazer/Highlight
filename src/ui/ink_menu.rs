//! GPUI views for the toolbar's color and shape-style commands.
use gpui::{
    Context, FocusHandle, Hsla, Render, Window, WindowAppearance, div, prelude::*, px, rgb, rgba, svg,
};

use std::time::Instant;

use super::{automation_geometry::{AutomationBounds, AutomationClientSize, automation_geometry_with_border}, menu_motion, settings::Language};
use crate::core::{InkSelection, ShapeContour, ShapeFill, ShapeStyle};
use super::toolbar::Button;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Choice {
    Ink(InkSelection),
    Custom,
    PickRgb,
    Eyedropper,
    Contour(ShapeContour),
    Fill(ShapeFill),
    Width(StrokeWidth),
    Overflow(Button),
    DimmingByPointer,
    OverflowContext(Button),
    Dismiss,
    LostActivation,
}

#[derive(Clone, Copy)]
pub(crate) enum Menu {
    Palette(InkSelection),
    Custom,
    Shape(ShapeStyle),
    Width(StrokeWidth),
    Overflow { commands: [Option<Button>; 6], dim_enabled: bool, focus: Option<Button> },
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum StrokeWidth {
    Thin,
    #[default]
    Medium,
    Thick,
}

impl StrokeWidth {
    const ALL: [Self; 3] = [Self::Thin, Self::Medium, Self::Thick];

    pub(crate) fn from_value(value: u8) -> Self {
        Self::ALL.into_iter().find(|width| width.value().get() == value).unwrap_or_default()
    }

    pub(crate) const fn value(self) -> std::num::NonZeroU8 {
        std::num::NonZeroU8::new(match self { Self::Thin => 2, Self::Medium => 4, Self::Thick => 8 }).unwrap()
    }

    fn caption(self, language: Language) -> &'static str {
        match self {
            Self::Thin => language.text("Тонкая", "Thin"),
            Self::Medium => language.text("Средняя", "Medium"),
            Self::Thick => language.text("Толстая", "Thick"),
        }
    }
}

const MENU_PADDING: i32 = 8;
const MENU_BORDER: i32 = 1;
const MENU_GAP: i32 = 4;
const PALETTE_GAP: i32 = 5;
const PALETTE_CUSTOM_HEIGHT: i32 = 34;
const CHOICE_SIDE: i32 = 32;
const OVERFLOW_ROW_HEIGHT: i32 = 34;
const OVERFLOW_CAMERA_EXTRA: i32 = 13;
const SWATCH_GAP: i32 = 6;
const SWATCH_EDGE_RGBA: u32 = 0x00000033;

fn swatch_border(sample: Hsla, high_contrast: bool) -> Hsla {
    if high_contrast { sample } else { rgba(SWATCH_EDGE_RGBA).into() }
}

fn shape_heading(dark: bool, system_text: Option<u32>, label: &'static str) -> gpui::Div {
    let color = system_text.unwrap_or(if dark { 0xbababa } else { 0x515151 });
    // r3 heading: 11 DIP type in a 15 DIP line, with 3 DIP above and below.
    div().flex_none().h(px(21.)).line_height(px(15.)).py(px(3.)).pl(px(7.))
        .text_size(px(11.)).text_color(rgb(color)).child(label)
}

fn menu_check_color(high_contrast: bool, accent: gpui::Rgba, selected_text: gpui::Rgba) -> gpui::Rgba {
    if high_contrast { selected_text } else { accent }
}

fn menu_check(picked: bool, high_contrast: bool, accent: gpui::Rgba, selected_text: gpui::Rgba) -> gpui::Div {
    div().w(px(16.))
        .text_color(menu_check_color(high_contrast, accent, selected_text))
        .when(!high_contrast, |e| e.w(px(15.)).flex_none().font_weight(gpui::FontWeight::EXTRA_BOLD))
        .child(if picked { "✓" } else { "" })
}

fn show_swatch_selection_border(state: ItemState, high_contrast: bool) -> bool {
    !high_contrast && state == ItemState::Swatch(true)
}

fn menu_focus_outline(dark: bool, high_contrast: bool) -> Option<u32> {
    (!high_contrast).then_some(if dark { 0xffffff } else { 0x111111 })
}

fn menu_pressed_color(dark: bool) -> u32 {
    if dark { 0x454545 } else { 0xe0e0e0 }
}
fn palette_thumb(viewport: f32, scroll_range: f32, offset: f32, track: f32) -> Option<(f32, f32)> {
    if viewport <= 0. || scroll_range <= 0. || track <= 0. { return None; }
    let height = (track * viewport / (viewport + scroll_range)).clamp(8_f32.min(track), track);
    Some(((track - height) * (offset / scroll_range).clamp(0., 1.), height))
}

const SWATCH_COUNT: i32 = InkSelection::SWATCHES.len() as i32;
pub(crate) const PALETTE_WIDTH: i32 = 2 * (MENU_PADDING + MENU_BORDER)
    + SWATCH_COUNT * CHOICE_SIDE
    + (SWATCH_COUNT - 1) * SWATCH_GAP;
pub(crate) const PALETTE_HEIGHT: i32 =
    2 * (MENU_PADDING + MENU_BORDER) + CHOICE_SIDE + PALETTE_GAP + PALETTE_CUSTOM_HEIGHT;

const SHAPE: [Choice; 5] = [
    Choice::Contour(ShapeContour::Dashed),
    Choice::Contour(ShapeContour::Solid),
    Choice::Fill(ShapeFill::Translucent),
    Choice::Fill(ShapeFill::Solid),
    Choice::Fill(ShapeFill::None),
];

impl Menu {
    pub(crate) fn nominal_size(self) -> (i32, i32) {
        match self {
            Self::Palette(_) => (PALETTE_WIDTH, PALETTE_HEIGHT),
            Self::Custom => (218, 78), // Two 34-DIP icon rows, plus padding and border.
            Self::Shape(_) => (260, 219),
            Self::Width(_) => (218, 2 * (4 + MENU_BORDER) + 3 * CHOICE_SIDE),
            Self::Overflow { commands, .. } => {
                let rows = commands.iter().flatten().count() as i32;
                // Five contiguous 34-DIP rows, 10 DIP for the card's
                // padding and border, and room for the camera's second line.
                let wrap = if commands.contains(&Some(Button::Camera)) { OVERFLOW_CAMERA_EXTRA } else { 0 };
                (218, 10 + OVERFLOW_ROW_HEIGHT * rows + wrap)
            }
        }
    }

    fn actions(self) -> Vec<Choice> {
        match self {
            Self::Palette(_) => InkSelection::SWATCHES
                .into_iter()
                .map(Choice::Ink)
                .chain([Choice::Custom])
                .collect(),
            Self::Custom => vec![Choice::PickRgb, Choice::Eyedropper],
            Self::Shape(_) => SHAPE.to_vec(),
            Self::Width(_) => StrokeWidth::ALL.map(Choice::Width).to_vec(),
            Self::Overflow { commands, .. } => commands.into_iter().flatten().map(Choice::Overflow).collect(),
        }
    }

    fn selected(self, action: Choice) -> bool {
        match (self, action) {
            (Self::Palette(current), Choice::Ink(ink)) => current == ink,
            (Self::Palette(InkSelection::Custom(_)), Choice::Custom) => true,
            (Self::Shape(style), Choice::Contour(contour)) => style.contour == contour,
            (Self::Shape(style), Choice::Fill(fill)) => style.fill == fill,
            (Self::Width(current), Choice::Width(width)) => current == width,
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ItemState {
    Command,
    Swatch(bool),
    CustomColor(bool),
    Contour(bool),
    Fill(bool),
    Width(bool),
}

impl ItemState {
    fn selection(self) -> Option<bool> {
        match self {
            Self::Command => None,
            Self::Swatch(value) | Self::CustomColor(value) | Self::Contour(value) | Self::Fill(value) | Self::Width(value) => Some(value),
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
            Self::Palette(_) => usize::from(index == 5),
            Self::Shape(_) => [1, 2, 5, 6, 7][index],
            Self::Custom | Self::Width(_) | Self::Overflow { .. } => index,
        }
    }

    fn items(self, language: Language) -> impl Iterator<Item = Item> {
        self.actions().into_iter().map(move |choice| {
            let selected = self.selected(choice);
            let state = match choice {
                Choice::Ink(_) => ItemState::Swatch(selected),
                Choice::Custom => ItemState::CustomColor(selected),
                Choice::Contour(_) => ItemState::Contour(selected),
                Choice::Fill(_) => ItemState::Fill(selected),
                Choice::Width(_) => ItemState::Width(selected),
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

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FocusPaint {
    pub(crate) choice: Choice,
    pub(crate) bounds: [f32; 4],
    pub(crate) mask: [f32; 4],
    pub(crate) scale: f32,
}

pub(crate) struct InkMenu {
    #[cfg(test)]
    focus_paint: std::rc::Rc<std::cell::Cell<Option<FocusPaint>>>,
    menu: Menu,
    pub(crate) overflow_parent: Option<Button>,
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
            .position(|(_, item)| match menu {
                Menu::Overflow { focus: Some(button), .. } => item.choice == Choice::Overflow(button),
                _ => item.state.selected(),
            })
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
            overflow_parent: None,
            #[cfg(test)]
            focus_paint: Default::default(),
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
        Choice::Width(StrokeWidth::Thin) => ("2 логических пикселей", "2 DIP"),
        Choice::Width(StrokeWidth::Medium) => ("4 логических пикселей", "4 DIP"),
        Choice::Width(StrokeWidth::Thick) => ("8 логических пикселей", "8 DIP"),
        Choice::Overflow(button) | Choice::OverflowContext(button) => return button.spec(language).1,
        Choice::DimmingByPointer => return Button::Dim.spec(language).1,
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
    pub(crate) fn focused_choice(&self, window: &Window) -> Option<Choice> {
        self.controls.iter().find(|(focus, _)| focus.is_focused(window)).map(|(_, item)| item.choice)
    }

    pub(crate) fn menu(&self) -> Menu { self.menu }

    #[cfg(test)]
    pub(crate) fn painted_choice_bounds(&self, choice: Choice) -> Option<super::automation_geometry::AutomationRect> {
        let index = self.controls.iter().position(|(_, item)| item.choice == choice)?;
        *self.automation_bounds[index].lock().ok()?
    }

    #[cfg(test)]
    pub(crate) fn palette_probe(&self) -> (Option<FocusPaint>, f32, f32) {
        (self.focus_paint.get(), f32::from(-self.scroll.offset().y), f32::from(self.scroll.max_offset().height))
    }

    pub(crate) fn reveal_focused_row(&mut self, window: &mut Window) {
        self.initial_scroll = self.controls.iter().enumerate()
            .find(|(_, (focus, _))| focus.is_focused(window))
            .map(|(index, (focus, _))| (self.menu.scroll_row(index), focus.clone()));
        window.refresh();
    }

    pub(crate) fn overflow_commands(&self) -> Option<[Option<Button>; 6]> {
        match self.menu {
            Menu::Overflow { commands, .. } => Some(commands),
            _ => None,
        }
    }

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
        let shape = matches!(self.menu, Menu::Shape(_));
        let overflow = matches!(self.menu, Menu::Overflow { .. });
        let custom = matches!(self.menu, Menu::Custom);
        let compact_palette = palette && window.viewport_size().height + px(0.5) < px(PALETTE_HEIGHT as f32);
        #[cfg(test)]
        self.focus_paint.set(None);
        let focus_outline = menu_focus_outline(dark, contrast.is_some());
        let pressed = rgb(menu_pressed_color(dark));
        let mut root = div()
            .id("ink-menu")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .gap(px(if palette { PALETTE_GAP } else if shape || overflow || custom || matches!(self.menu, Menu::Width(_)) { 0 } else { MENU_GAP } as f32))
            .p(px(if palette { MENU_PADDING as f32 } else { 4. }))
            .when(compact_palette, |root| root.pr(px(22.)))
            // Leave a complete 32-DIP target inside very short viewports;
            // the full palette and the F-low reference keep their padding.
            .when(compact_palette && window.viewport_size().height < px((CHOICE_SIDE + MENU_PADDING + 2 * MENU_BORDER) as f32), |root| {
                let clearance = window.viewport_size().height - px((CHOICE_SIDE + 2 * MENU_BORDER) as f32);
                root.py((clearance / 2.).clamp(px(0.), px(2.)))
            })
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
                        ("escape", Some(_)) => {
                            if !event.is_held { (view.dispatch)(Choice::Dismiss); }
                        }
                        ("enter" | "space", Some(index)) if !event.is_held => (view.dispatch)(view.controls[index].1.choice),
                        ("enter" | "space", _) => {},
                        ("f10", Some(index)) if mods.shift => {
                            if let Choice::Overflow(button @ (Button::Rectangle | Button::Ellipse)) = view.controls[index].1.choice {
                                (view.dispatch)(Choice::OverflowContext(button));
                            } else { return; }
                        }
                        ("left" | "right", Some(index)) if palette && index < 5 => {
                            let step = if key == "left" { 4 } else { 1 };
                            view.focus_item((index + step) % 5, window);
                        }
                        ("up" | "down", Some(index)) if palette => {
                            view.focus_item(if index < 5 { 5 } else { 0 }, window)
                        }
                        ("left" | "right", Some(index)) if matches!(view.menu, Menu::Overflow { .. }) => {
                            let step = if key == "left" { len - 1 } else { 1 };
                            view.focus_item((index + step) % len, window);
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
        let mut swatches = div().flex().flex_none().gap(px(SWATCH_GAP as f32));
        for (index, (focus, item)) in self.controls.iter().enumerate() {
            let Item { choice: action, name, state } = *item;
            let picked = state.selected();
            let hover = if picked { rgb(super::toolbar::selected_hover(dark)) } else { hover };
            let swatch = matches!(state, ItemState::Swatch(_));
            let overflow_camera = action == Choice::Overflow(Button::Camera);
            // Use the camera target's own border for its focus outline. Keep
            // the content inset unchanged and reserve the border in both states.
            let camera_focus_border = overflow_camera && focus_outline.is_some();
            let row = div()
                .id(("ink-menu-choice", index))
                .track_focus(focus)
                .when(palette, |row| {
                    let height = if !swatch && !compact_palette { PALETTE_CUSTOM_HEIGHT } else { CHOICE_SIDE };
                    row.h(px(height as f32))
                })
                .when(!palette, |row| {
                    let height = if overflow_camera {
                        OVERFLOW_ROW_HEIGHT + OVERFLOW_CAMERA_EXTRA
                    } else {
                        CHOICE_SIDE
                    };
                    // The nominal overflow card already budgets the extra space;
                    // give it to the actual target without capping wrapped content.
                    row.min_h(px(height as f32)).py(px(if camera_focus_border { 3. } else { 4. }))
                })
                .flex_none()
                // Fill the padded viewport when intrinsic sizing leaves spare
                // device pixels. Never shrink either row below its content.
                .when(custom, |row| row.flex_grow())
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(5.))
                .border_1()
                .when(camera_focus_border, |row| row.border_2())
                .border_color(if show_swatch_selection_border(state, contrast.is_some()) {
                    accent
                } else {
                    surface
                })
                .when(picked, |e| e.bg(selected).text_color(selected_text))
                .hover(move |e| if contrast.is_none() { e.bg(hover) } else if !swatch { e.underline() } else { e })
                .active(move |e| if contrast.is_some() { e.border_color(foreground).border_dashed() } else { e.bg(pressed) })
                .focus(move |e| if focus_outline.is_none() { e.border_color(foreground) } else { e })
                .when(palette && !swatch, |row| {
                    row.border_0().border_t_1().border_color(border)
                        .rounded_t(px(0.)).pb(px(1.))
                })
                .when_some(focus_outline.filter(|_| focus.is_focused(window)), |row, color| {
                    if camera_focus_border {
                        row.border_color(rgb(color))
                    } else {
                        // Cover the outer row without changing layout or UIA bounds.
                        let side = if palette && !swatch { 0. } else { -1. };
                        let outline = div().absolute()
                            .top(px(-1.)).right(px(side)).bottom(px(side)).left(px(side))
                            .rounded(px(4.)).border_2().border_color(rgb(color));
                        #[cfg(test)]
                        let outline = outline.when(compact_palette, |outline| {
                            let sample = self.focus_paint.clone();
                            outline.child(gpui::canvas(|_, _, _| (), move |bounds: gpui::Bounds<gpui::Pixels>, (), w, _| {
                                // The absolute child offsets cancel the outline's 2-DIP border.
                                let edges = |r: gpui::Bounds<gpui::Pixels>| {
                                    [r.left(), r.top(), r.right(), r.bottom()].map(f32::from)
                                };
                                sample.set(Some(FocusPaint { choice: action, bounds: edges(bounds),
                                    mask: edges(w.content_mask().bounds), scale: w.scale_factor() }));
                            }).absolute().top(px(-2.)).right(px(-2.)).bottom(px(-2.)).left(px(-2.)))
                        });
                        row.relative().child(outline)
                    }
                })
                .child(automation_geometry_with_border(self.automation_bounds[index].clone(),
                    if palette && !swatch { [px(1.), px(0.), px(0.), px(0.)] }
                    else { [px(if camera_focus_border { 2. } else { 1. }); 4] },
                    self.automation_client_size))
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
                         let action = if action == Choice::Overflow(Button::Dim) { Choice::DimmingByPointer } else { action };
                         (view.dispatch)(action);
                     }
                 }));
            let row = if let Choice::Overflow(button @ (Button::Dim | Button::Rectangle | Button::Ellipse)) = action {
                row.on_mouse_down(gpui::MouseButton::Right, cx.listener(move |view, _, _, cx| {
                    if view.leaving.is_none() { (view.dispatch)(Choice::OverflowContext(button)); }
                    cx.stop_propagation();
                }))
            } else { row };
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
                    row.group(hover_group.clone()).w(px(CHOICE_SIDE as f32))
                        .justify_center()
                        .child(
                            div()
                                .size(px(20.))
                                .rounded(px(4.))
                                .border_1()
                                .border_color(swatch_border(sample.into(), contrast.is_some()))
                                .when(contrast.is_some(), |e|
                                    e.group_hover(hover_group, move |style| style.border_color(hover_edge).border_dashed()))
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
                root = root.child(std::mem::replace(&mut swatches, div()));
            }
            if shape && (index == 0 || index == 2) {
                if index == 2 {
                    root = root.child(div().flex_none().py(px(3.)).px(px(4.))
                        .child(div().h(px(1.)).bg(border)));
                }
                root = root.child(shape_heading(dark, contrast.map(|colors| colors.text), if index == 0 {
                    self.language.text("Контур", "Outline")
                } else {
                    self.language.text("Заливка", "Fill")
                }));
            }
            let icon = match action {
                Choice::Custom | Choice::Eyedropper => Some("eyedropper.svg"),
                Choice::PickRgb => Some("color.svg"),
                Choice::Overflow(button) => Some(button.spec(self.language).0),
                _ => None,
            };
            root = root.child(
                row.px(px(if camera_focus_border { 6. } else { 7. }))
                    .children(
                        icon.map(|path| {
                            let color = if picked { selected_text } else { foreground };
                            let muted = action == Choice::Overflow(Button::Dim)
                                && matches!(self.menu, Menu::Overflow { dim_enabled: false, .. });
                            super::toolbar::command_icon(path, muted, color, surface)
                        }),
                    )
                    .when(matches!(self.menu, Menu::Shape(_) | Menu::Width(_)), |e| {
                        e.child(menu_check(picked, contrast.is_some(), accent, selected_text))
                    })
                    .children(match action {
                        Choice::Fill(fill) => {
                             let ink = if picked { selected_text } else { foreground };
                             let fill_ink = if contrast.is_some() { ink } else { accent };
                             Some(fill_sample(fill, ink.into(), fill_ink.into()))
                         }
                        _ => None,
                    })
                    .children(match action {
                        Choice::Width(width) => Some(div().w(px(49.)).h(px(f32::from(width.value().get())))
                            .rounded(px(4.)).bg(if picked { selected_text } else { foreground })),
                        _ => None,
                    })
                    .child(div().min_w(px(0.)).when(action != Choice::Custom, |label| label.flex_1())
                        .whitespace_normal().line_height(px(16.)).child(match action {
                            Choice::Width(width) => width.caption(self.language),
                            _ => name,
                        }))
                    .when(action == Choice::Custom && picked, |row| {
                        row.child(menu_check(true, contrast.is_some(), accent, selected_text))
                    }),
            );
        }
        let mut card = div().relative().size_full().top(px(offset)).opacity(alpha).child(root);
        if compact_palette {
            // Paint in a separate gutter, after the viewport has applied wheel
            // or focus scrolling. No part of the indicator overlaps a choice.
            let scroll = self.scroll.clone();
            let ink = contrast.map_or(rgb(if dark { 0xa6a6a6 } else { 0x757575 }), |c| rgb(c.text));
            card = card.child(div().absolute().right(px(4.)).top(px(4.)).bottom(px(4.)).w(px(8.))
                .flex().flex_col().items_center()
                .child(div().text_size(px(8.)).line_height(px(8.)).text_color(ink).child("▴"))
                .child(gpui::canvas(|_, _, _| (), move |bounds, (), w, _| {
                    let viewport = f32::from(scroll.bounds().size.height);
                    let range = f32::from(scroll.max_offset().height);
                    let offset = f32::from(-scroll.offset().y);
                    if let Some((top, height)) = palette_thumb(viewport, range, offset, f32::from(bounds.size.height)) {
                        let thumb = gpui::Bounds::new(
                            gpui::point(bounds.origin.x + px(1.), bounds.origin.y + px(top)),
                            gpui::size(px(6.), px(height)),
                        );
                        w.paint_quad(gpui::fill(thumb, ink).corner_radii(px(3.)));
                    }
                }).w_full().flex_1())
                .child(div().text_size(px(8.)).line_height(px(8.)).text_color(ink).child("▾")));
        }
        frame.child(card)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "opens a synthetic palette window"]
    fn palette_layout_preserves_four_inner_margins() {
        use std::{cell::Cell, rc::Rc};
        let observed = Rc::new(Cell::new(None));
        let output = observed.clone();
        gpui::Application::new().with_assets(crate::ui::Icons).run(move |cx| {
            cx.open_window(
                gpui::WindowOptions {
                    titlebar: None,
                    window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::centered(
                        None,
                        gpui::size(px(PALETTE_WIDTH as f32), px(PALETTE_HEIGHT as f32)),
                        cx,
                    ))),
                    ..Default::default()
                },
                move |w, cx| {
                    let menu = cx.new(|cx| InkMenu::new(
                        Menu::Palette(InkSelection::Automatic), false, Language(false),
                        |w| {
                            let size = w.viewport_size();
                            let scale = f64::from(w.scale_factor());
                            Some([size.width, size.height].map(|value| f64::from(f32::from(value)) * scale))
                        },
                        |_| {}, |_| {}, w, cx,
                    ));
                    let probe = menu.clone();
                    w.on_next_frame(move |w, _| {
                        w.on_next_frame(move |w, cx| {
                            let scale = f64::from(w.scale_factor());
                            let dip = |value: f64| (value / scale).round() as i32;
                            let edges = probe.read(cx).automation_bounds.iter().map(|slot| {
                                slot.lock().unwrap().unwrap().edges.map(dip)
                            }).collect::<Vec<_>>();
                            for (index, [left, top, right, bottom]) in edges[..5].iter().copied().enumerate() {
                                assert_eq!([right - left, bottom - top], [32; 2]);
                                if index > 0 { assert_eq!(left - edges[index - 1][2], 6); }
                            }
                            assert_eq!(edges[5][1] - edges[4][3], 5);
                            assert_eq!(edges[5][3] - edges[5][1], 34);
                            let margins = [edges[0][0] - 1, PALETTE_WIDTH - edges[4][2] - 1,
                                edges[0][1] - 1, PALETTE_HEIGHT - edges[5][3] - 1];
                            eprintln!("Palette inner L/R/T/B: {margins:?} DIP");
                            output.set(Some(margins));
                            cx.quit();
                        });
                        w.refresh();
                    });
                    menu
                },
            ).unwrap();
        });
        assert_eq!(observed.get(), Some([8; 4]));
    }

    #[test]
    #[ignore = "opens an owned overflow menu and dispatches only window-local keys"]
    fn overflow_menu_moves_focus_without_executing_and_restores_child_focus() {
        use std::{cell::{Cell, RefCell}, rc::Rc};
        let done = Rc::new(Cell::new(false));
        let output = done.clone();
        gpui::Application::new().with_assets(crate::ui::Icons).run(move |cx| {
            cx.open_window(gpui::WindowOptions { titlebar: None, ..Default::default() }, move |w, cx| {
                let actions = Rc::new(RefCell::new(Vec::new()));
                let observed = actions.clone();
                let menu = cx.new(|cx| InkMenu::new(
                    Menu::Overflow { commands: [Some(Button::Shape), Some(Button::Dim), Some(Button::Rectangle), None, None, None],
                        dim_enabled: true, focus: Some(Button::Dim) },
                    false, Language(false), |_| None, |_| {}, move |choice| observed.borrow_mut().push(choice), w, cx,
                ));
                let probe = menu.clone();
                w.on_next_frame(move |w, cx| {
                    let focused = |menu: &InkMenu, w: &Window| menu.controls.iter()
                        .find(|(focus, _)| focus.is_focused(w)).map(|(_, item)| item.choice);
                    assert_eq!(focused(probe.read(cx), w), Some(Choice::Overflow(Button::Dim)));
                    assert!(w.dispatch_keystroke(gpui::Keystroke::parse("down").unwrap(), cx));
                    assert_eq!(focused(probe.read(cx), w), Some(Choice::Overflow(Button::Rectangle)));
                    assert!(actions.borrow().is_empty());
                    for key in ["shift-f10", "up", "enter", "escape"] {
                        assert!(w.dispatch_keystroke(gpui::Keystroke::parse(key).unwrap(), cx), "{key}");
                    }
                    assert_eq!(actions.borrow().as_slice(), [Choice::OverflowContext(Button::Rectangle),
                        Choice::Overflow(Button::Dim), Choice::Dismiss]);
                    output.set(true);
                    cx.quit();
                });
                menu
            }).unwrap();
        });
        assert!(done.get());
    }

    #[test]
    fn width_menu_keeps_exactly_one_selection_and_approved_names() {
        let dictionary = include_str!("../../docs/design/copy.md");
        let initial = crate::core::Style::default().width;
        assert_eq!(StrokeWidth::from_value(initial.get()).value(), initial);
        assert_eq!(StrokeWidth::ALL.map(|width| width.value().get()), [2, 4, 8]);
        for current in StrokeWidth::ALL {
            let menu = Menu::Width(current);
            for (ru, en) in menu.items(Language(true)).zip(menu.items(Language(false))) {
                let Choice::Width(width) = en.choice else { panic!("not a width option") };
                assert_eq!(en.state.selection(), Some(width == current));
                assert_eq!(ru.state, en.state);
                for (a, b) in [(ru.name, en.name), (width.caption(Language(true)), width.caption(Language(false)))] {
                    assert!(dictionary.lines().any(|line| line == format!("| {a} | {b} |")));
                }
            }
            assert_eq!(menu.items(Language(false)).filter(|item| item.state.selected()).count(), 1);
        }
    }

    #[test]
    fn shape_group_headings_use_muted_or_system_text_color() {
        let reference = include_str!("../../docs/design/index.html");
        assert!(reference.contains(".group{font-size:11px;color:var(--muted)"));
        for (dark, system_text, expected) in [
            (false, None, 0x515151), (true, None, 0xbababa),
            (false, Some(0x44ee55), 0x44ee55), (true, Some(0x44ee55), 0x44ee55),
        ] {
            let mut heading = shape_heading(dark, system_text, "Outline");
            assert_eq!(heading.style().text.as_ref().and_then(|text| text.color),
                Some(rgb(expected).into()));
        }
    }

    #[test]
    fn menu_check_uses_approved_weight_and_width_in_ordinary_themes() {
        let reference = include_str!("../../docs/design/index.html")
            .split_once(".check{").unwrap().1.split_once('}').unwrap().0;
        assert!(reference.split(';').any(|rule| rule == "font-weight:800"));
        assert!(reference.split(';').any(|rule| rule == "flex:0 0 15px"));
        for high_contrast in [false, true] {
            let width = if high_contrast { 16. } else { 15. };
            let mut mark = menu_check(true, high_contrast, rgb(0x005a9e), rgb(0xffffff));
            let style = mark.style();
            assert_eq!(style.text.as_ref().and_then(|text| text.font_weight).map(|weight| weight.0),
                (!high_contrast).then_some(800.));
            assert_eq!(style.size.width, Some(px(width).into()));
            assert_eq!(style.flex_shrink, (!high_contrast).then_some(0.));
        }
    }

    #[test]
    fn menu_check_uses_design_accent_or_system_selection_text() {
        let reference = include_str!("../../docs/design/index.html")
            .split_once(".check{").unwrap().1.split_once('}').unwrap().0;
        assert!(reference.split(';').any(|rule| rule == "color:var(--accent)"));
        for (accent, selected_text) in [(0x005a9e, 0x1b1b1b), (0x79bcff, 0xf5f5f5), (0xffff00, 0x000000)] {
            let (accent, selected_text) = (rgb(accent), rgb(selected_text));
            assert_eq!(menu_check_color(false, accent, selected_text), accent);
            assert_eq!(menu_check_color(true, accent, selected_text), selected_text);
        }
    }

    #[test]
    fn menu_focus_and_press_use_approved_theme_tokens() {
        let reference = include_str!("../../docs/design/index.html");
        assert!(reference.contains(".sample,.square,.row):focus-visible{outline:2px solid var(--focus);outline-offset:-2px}"));
        assert!(reference.contains(".sample,.square,.row):active{background:var(--pressed)}"));
        for (dark, focus, pressed) in [(false, 0x111111, 0xe0e0e0), (true, 0xffffff, 0x454545)] {
            assert_eq!(menu_focus_outline(dark, false), Some(focus));
            assert_eq!(menu_focus_outline(dark, true), None);
            assert_eq!(menu_pressed_color(dark), pressed);
        }
    }

    #[test]
    fn palette_selection_border_marks_only_selected_swatches_in_ordinary_themes() {
        let reference = include_str!("../../docs/design/index.html")
            .split_once(".sample.selected{").unwrap().1.split_once('}').unwrap().0;
        assert!(reference.split(';').any(|rule| rule == "box-shadow:inset 0 0 0 1px var(--accent)"));
        for color in InkSelection::SWATCHES.into_iter().chain([InkSelection::Custom([0xca, 0x35, 0x38])]) {
            let menu = Menu::Palette(color);
            let outlined: Vec<_> = menu.items(Language(false))
                .filter(|item| show_swatch_selection_border(item.state, false))
                .map(|item| item.choice).collect();
            if InkSelection::SWATCHES.contains(&color) {
                assert_eq!(outlined, [Choice::Ink(color)]);
            } else {
                assert!(outlined.is_empty());
            }
            assert!(menu.items(Language(false)).all(|item| !show_swatch_selection_border(item.state, true)));
        }
        assert!(!show_swatch_selection_border(ItemState::Contour(true), false));
        assert!(!show_swatch_selection_border(ItemState::Fill(true), false));
    }

    #[test]
    fn palette_chip_border_matches_approved_alpha_without_overriding_contrast() {
        let reference = include_str!("../../docs/design/index.html")
            .split_once(".chip{").unwrap().1.split_once('}').unwrap().0;
        assert!(reference.split(';').any(|rule| rule == "border:1px solid #0003"));
        for sample in [0x2469bf, 0xe6e6e6] {
            let sample = rgb(sample).into();
            assert_eq!(swatch_border(sample, false), rgba(0x00000033).into());
            assert_eq!(swatch_border(sample, true), sample);
        }
    }

    #[test]
    fn palette_labels_match_the_approved_dictionary_in_order() {
        let dictionary = include_str!("../../docs/design/copy.md");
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
    fn palette_thumb_tracks_scroll_without_exceeding_its_gutter() {
        assert_eq!(palette_thumb(89., 0., 0., 34.), None);
        assert_eq!(palette_thumb(50., 50., 0., 34.), Some((0., 17.)));
        assert_eq!(palette_thumb(50., 50., 25., 34.), Some((8.5, 17.)));
        assert_eq!(palette_thumb(50., 50., 60., 34.), Some((17., 17.)));
    }

    #[test]
    fn custom_rgb_never_selects_a_preset_and_shape_has_two_independent_checks() {
        let palette = Menu::Palette(InkSelection::Custom(InkSelection::Amber.rgb(true)));
        let palette: Vec<_> = palette.items(Language(false)).collect();
        assert_eq!(palette[2].choice, Choice::Ink(InkSelection::Amber));
        assert!(palette[..5].iter().all(|item| item.state == ItemState::Swatch(false)));
        assert_eq!(palette[5].state, ItemState::CustomColor(true));
        let automatic: Vec<_> = Menu::Palette(InkSelection::Automatic).items(Language(false)).collect();
        assert_eq!(automatic[0].state, ItemState::Swatch(true));
        assert_eq!(automatic[5].state, ItemState::CustomColor(false));
        assert_eq!(palette[2].state.selection(), Some(false));
        let shape: Vec<_> = Menu::Shape(ShapeStyle::default()).items(Language(false))
            .map(|item| item.state).collect();
        assert_eq!(shape, [ItemState::Contour(true), ItemState::Contour(false),
            ItemState::Fill(true), ItemState::Fill(false), ItemState::Fill(false)]);
    }
}
