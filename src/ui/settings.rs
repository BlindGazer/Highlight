use std::{io, path::PathBuf};

use gpui::{
    App, Context, Div, FocusHandle, FontWeight, Hsla, Render, ScrollHandle, Stateful, Window,
    WindowAppearance, WindowControlArea, div, prelude::*, px, rgb, svg,
};

use super::automation_geometry::{AutomationBounds, AutomationClientSize, automation_geometry};

#[derive(Clone, Copy)]
pub(crate) struct Language(pub(crate) bool);

impl Language {
    pub(crate) fn text(self, ru: &'static str, en: &'static str) -> &'static str {
        if self.0 { ru } else { en }
    }
}

pub(crate) struct DraftTile {
    pub(crate) path: PathBuf,
    pub(crate) image: std::sync::Arc<gpui::Image>,
}
pub(crate) enum SettingsCommand {
    Choose,
    Disable,
    Open(PathBuf),
    Clear(PathBuf, Vec<PathBuf>),
}
#[derive(Clone, Copy)]
enum Operation {
    Folder,
    Open,
    Clear,
}
fn resolve_confirmation(
    snapshot: &mut Option<(PathBuf, Vec<PathBuf>)>,
    delete: bool,
) -> Option<SettingsCommand> {
    let (folder, paths) = snapshot.take()?;
    delete.then_some(SettingsCommand::Clear(folder, paths))
}
fn columns(width: f32) -> usize {
    if width <= 235. {
        1
    } else if width <= 370. {
        2
    } else {
        3
    }
}

pub(crate) enum DraftFolder {
    Disabled,
    SettingUnreadable(io::ErrorKind),
    Available(PathBuf, Vec<DraftTile>),
    Unavailable(PathBuf, io::ErrorKind),
}

impl DraftFolder {
    fn path(&self) -> Option<&std::path::Path> {
        match self {
            Self::Disabled | Self::SettingUnreadable(_) => None,
            Self::Available(path, _) | Self::Unavailable(path, _) => Some(path),
        }
    }

    fn tiles(&self) -> &[DraftTile] {
        match self {
            Self::Available(_, t) => t,
            _ => &[],
        }
    }
    fn open_tile(&self, index: usize, expected: Option<&std::path::Path>) -> Option<SettingsCommand> {
        let path = &self.tiles().get(index)?.path;
        if expected.is_some_and(|p| p != path) { return None; }
        Some(SettingsCommand::Open(path.clone()))
    }
    fn snapshot(&self) -> Option<(PathBuf, Vec<PathBuf>)> {
        let Self::Available(path, tiles) = self else {
            return None;
        };
        (!tiles.is_empty()).then(|| (path.clone(), tiles.iter().map(|t| t.path.clone()).collect()))
    }
    fn count(&self) -> Option<usize> {
        match self {
            Self::Available(_, n) => Some(n.len()),
            Self::Disabled | Self::SettingUnreadable(_) | Self::Unavailable(..) => None,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum FolderCommand {
    Choose,
    Disable,
    RequestClear,
}

pub(crate) struct FolderButton {
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    pub(crate) enabled: bool,
}

pub(crate) struct AutomationButton {
    pub(crate) presentation: FolderButton,
    pub(crate) command: Option<FolderCommand>,
    pub(crate) focused: bool,
    pub(crate) bounds: AutomationBounds,
}

impl FolderCommand {
    pub(crate) fn presentation(
        self,
        language: Language,
        has_path: bool,
        busy: bool,
    ) -> FolderButton {
        let (id, name, available) = match self {
            Self::Choose => (
                "change-folder",
                if has_path {
                    language.text("Изменить", "Change")
                } else {
                    language.text("Выбрать папку", "Choose folder")
                },
                true,
            ),
            Self::RequestClear => (
                "delete-drafts",
                language.text("Удалить все черновики", "Delete all drafts"),
                has_path,
            ),
            Self::Disable => (
                "disable-folder",
                language.text("Отключить", "Disable"),
                has_path,
            ),
        };
        FolderButton {
            id,
            name,
            enabled: available && !busy,
        }
    }
}

#[cfg(test)]
#[test]
fn folder_command_presentation_matches_action_state() {
    let choose = FolderCommand::Choose;
    let disable = FolderCommand::Disable;
    assert_eq!(
        choose.presentation(Language(true), true, false).name,
        "Изменить"
    );
    assert_eq!(
        choose.presentation(Language(false), true, false).name,
        "Change"
    );
    assert_eq!(
        choose.presentation(Language(false), false, false).name,
        "Choose folder"
    );
    assert_eq!(
        choose.presentation(Language(true), false, false).name,
        "Выбрать папку"
    );
    assert_eq!(
        disable.presentation(Language(true), true, false).name,
        "Отключить"
    );
    assert_eq!(
        disable.presentation(Language(false), true, false).name,
        "Disable"
    );
    assert_eq!(
        choose.presentation(Language(false), false, false).id,
        "change-folder"
    );
    assert_eq!(
        disable.presentation(Language(false), true, false).id,
        "disable-folder"
    );
    assert!(choose.presentation(Language(false), false, false).enabled);
    assert!(!choose.presentation(Language(false), true, true).enabled);
    assert!(disable.presentation(Language(false), true, false).enabled);
    assert!(!disable.presentation(Language(false), false, false).enabled);
    assert!(!disable.presentation(Language(false), true, true).enabled);
}

pub(crate) struct Settings {
    language: Language,
    folder: DraftFolder,
    error: Option<io::ErrorKind>,
    busy: bool,
    trash: FocusHandle,
    cancel: FocusHandle,
    confirm: FocusHandle,
    tiles: Vec<FocusHandle>,
    confirmation: Option<(PathBuf, Vec<PathBuf>)>,
    operation: Operation,
    choose: FocusHandle,
    disable: FocusHandle,
    scroll: ScrollHandle,
    dispatch: fn(SettingsCommand) -> bool,
    update_automation: Box<dyn Fn([AutomationButton; 3])>,
    automation_client_size: AutomationClientSize,
    choose_bounds: AutomationBounds,
    disable_bounds: AutomationBounds,
    trash_bounds: AutomationBounds,
}

impl Settings {
    pub(crate) fn new(
        language: Language,
        folder: DraftFolder,
        dispatch: fn(SettingsCommand) -> bool,
        update_automation: Box<dyn Fn([AutomationButton; 3])>,
        automation_client_size: AutomationClientSize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let choose = cx.focus_handle().tab_stop(true).tab_index(1);
        let disable = cx.focus_handle().tab_stop(true).tab_index(2);
        window.focus(&choose);
        Self {
            trash: cx.focus_handle().tab_stop(true).tab_index(3),
            cancel: cx.focus_handle(),
            confirm: cx.focus_handle(),
            tiles: Self::handles(&folder, cx),
            confirmation: None,
            operation: Operation::Folder,
            language,
            folder,
            error: None,
            busy: false,
            choose,
            disable,
            scroll: ScrollHandle::new(),
            dispatch,
            update_automation,
            automation_client_size,
            choose_bounds: Default::default(),
            disable_bounds: Default::default(),
            trash_bounds: Default::default(),
        }
    }

    fn handles(folder: &DraftFolder, cx: &Context<Self>) -> Vec<FocusHandle> {
        folder
            .tiles()
            .iter()
            .enumerate()
            .map(|(index, _)| {
                cx.focus_handle()
                    .tab_stop(true)
                    .tab_index(4 + index as isize)
            })
            .collect()
    }
    fn replace(&mut self, folder: DraftFolder, window: &mut Window, cx: &Context<Self>) {
        if self
            .folder
            .tiles()
            .iter()
            .map(|t| &t.path)
            .ne(folder.tiles().iter().map(|t| &t.path))
        {
            if self.tiles.iter().any(|h| h.is_focused(window))
                || self.confirmation.is_some()
                || (folder.tiles().is_empty() && self.trash.is_focused(window))
            {
                window.focus(&self.choose);
            }
            self.confirmation = None;
            self.tiles = Self::handles(&folder, cx);
        }
        self.folder = folder;
    }
    pub(crate) fn refresh(
        &mut self,
        folder: DraftFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(folder, window, cx);
        self.publish_automation(window);
        cx.notify();
    }

    pub(crate) fn discard_pending_command(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.busy = false;
        self.publish_automation(window);
        cx.notify();
    }

    pub(crate) fn finish(
        &mut self,
        folder: DraftFolder,
        result: io::Result<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.error = result.err().map(|error| error.kind());
        self.busy = false;
        self.replace(folder, window, cx);
        if self.folder.path().is_none() && self.disable.is_focused(window) {
            window.focus(&self.choose);
        }
        self.publish_automation(window);
        cx.notify();
    }

    pub(crate) fn automation_buttons(&self, window: &Window) -> [AutomationButton; 3] {
        let describe = |command: FolderCommand, focus: &FocusHandle, bounds: &AutomationBounds| {
            let presentation = self.presentation(command);
            // The Win32 provider combines logical focus with live HWND focus.
            let focused = presentation.enabled && focus.is_focused(window);
            AutomationButton {
                presentation,
                command: Some(command),
                focused,
                bounds: bounds.clone(),
            }
        };
        [
            describe(FolderCommand::Choose, &self.choose, &self.choose_bounds),
            describe(FolderCommand::Disable, &self.disable, &self.disable_bounds),
            describe(FolderCommand::RequestClear, &self.trash, &self.trash_bounds),
        ]
    }

    fn presentation(&self, command: FolderCommand) -> FolderButton {
        command.presentation(
            self.language,
            if matches!(command, FolderCommand::RequestClear) {
                !self.folder.tiles().is_empty()
            } else {
                self.folder.path().is_some()
            },
            self.busy || self.confirmation.is_some(),
        )
    }
    fn publish_automation(&self, window: &Window) {
        (self.update_automation)(self.automation_buttons(window));
    }

    pub(crate) fn focus_folder_command(
        &self,
        command: FolderCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.presentation(command).enabled {
            return false;
        }
        let focus = match command {
            FolderCommand::Choose => &self.choose,
            FolderCommand::Disable => &self.disable,
            FolderCommand::RequestClear => &self.trash,
        };
        window.focus(focus);
        self.publish_automation(window);
        self.scroll.scroll_to_item(1);
        cx.notify();
        focus.is_focused(window)
    }

    pub(crate) fn invoke(
        &mut self,
        command: FolderCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.presentation(command).enabled {
            return;
        }
        let action = match command {
            FolderCommand::Choose => SettingsCommand::Choose,
            FolderCommand::Disable => SettingsCommand::Disable,
            FolderCommand::RequestClear => {
                self.confirmation = self.folder.snapshot();
                window.focus(&self.cancel);
                self.publish_automation(window);
                cx.notify();
                return;
            }
        };
        self.submit(action, window, cx);
    }
    fn submit(&mut self, command: SettingsCommand, window: &Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.operation = match command {
            SettingsCommand::Open(_) => Operation::Open,
            SettingsCommand::Clear(..) => Operation::Clear,
            _ => Operation::Folder,
        };
        self.busy = true;
        self.error = None;
        self.publish_automation(window);
        if !(self.dispatch)(command) {
            self.busy = false;
            self.error = Some(io::ErrorKind::Other);
            self.publish_automation(window);
        }
        cx.notify();
    }

    fn row_offset(&self) -> usize {
        3 + usize::from(self.error.is_some())
    }
    fn answer(&mut self, yes: bool, w: &mut Window, cx: &mut Context<Self>) {
        let command = resolve_confirmation(&mut self.confirmation, yes);
        w.focus(&self.trash);
        if let Some(command) = command {
            self.submit(command, w, cx);
        }
        self.publish_automation(w);
        cx.notify();
    }
    fn button(&self, command: FolderCommand, colors: Colors, cx: &Context<Self>) -> Stateful<Div> {
        let FolderButton { id, name, enabled } = self.presentation(command);
        let focus = match command {
            FolderCommand::Choose => &self.choose,
            FolderCommand::Disable => &self.disable,
            FolderCommand::RequestClear => &self.trash,
        };
        div()
            .id(id)
            .flex_none()
            .px(px(8.))
            .py(px(4.))
            .text_size(px(12.))
            .rounded(px(4.))
            .border_1()
            .border_color(colors.stroke)
            .child(name)
            .child(automation_geometry(
                match command {
                    FolderCommand::Choose => self.choose_bounds.clone(),
                    FolderCommand::Disable => self.disable_bounds.clone(),
                    FolderCommand::RequestClear => self.trash_bounds.clone(),
                },
                px(1.),
                self.automation_client_size,
            ))
            .when(!enabled, |e| e.text_color(colors.disabled))
            .when(enabled, |e| {
                e.track_focus(focus)
                    .hover(move |e| {
                        if colors.contrast {
                            e.underline()
                        } else {
                            e.bg(colors.hover)
                        }
                    })
                    .active(move |e| {
                        if colors.contrast {
                            e.border_dashed()
                        } else {
                            e.bg(colors.pressed)
                        }
                    })
                    .focus(move |e| e.border_color(colors.ink))
                    .on_any_mouse_down(cx.listener(move |view, _, window, _| {
                        // GPUI 0.2.2 dispatches bubble listeners in reverse order.
                        // Perform the same default focus here so the snapshot is
                        // current before the default listener reaches this button.
                        if !window.default_prevented() {
                            let focus = match command {
                                FolderCommand::Choose => &view.choose,
                                FolderCommand::Disable => &view.disable,
                                FolderCommand::RequestClear => &view.trash,
                            };
                            window.focus(focus);
                            window.prevent_default();
                            view.publish_automation(window);
                        }
                    }))
                    .on_click(cx.listener(move |view, event, window, cx| {
                        if matches!(event, gpui::ClickEvent::Mouse(_)) {
                            view.invoke(command, window, cx);
                        }
                    }))
            })
    }
}

#[derive(Clone, Copy)]
struct Colors {
    base: Hsla,
    card: Hsla,
    ink: Hsla,
    muted: Hsla,
    stroke: Hsla,
    hover: Hsla,
    pressed: Hsla,
    disabled: Hsla,
    contrast: bool,
}

impl Colors {
    fn standard(appearance: WindowAppearance) -> Self {
        let values = match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => [
                0x202020, 0x2b2b2b, 0xf5f5f5, 0xbababa, 0x494949, 0x3b3b3b, 0x454545, 0x888888,
            ],
            _ => [
                0xf4f4f4, 0xffffff, 0x1b1b1b, 0x515151, 0xdbdbdb, 0xededed, 0xe0e0e0, 0x767676,
            ],
        };
        let [base, card, ink, muted, stroke, hover, pressed, disabled] =
            values.map(|v| rgb(v).into());
        Self {
            base,
            card,
            ink,
            muted,
            stroke,
            hover,
            pressed,
            disabled,
            contrast: false,
        }
    }
}

fn section(label: &'static str) -> Div {
    div()
        .text_size(px(16.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(label)
}

fn notice(title: &'static str, detail: &'static str, colors: Colors) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .rounded(px(8.))
        .border_1()
        .border_color(colors.stroke)
        .bg(colors.card)
        .p(px(10.))
        .child(section(title))
        .child(
            div()
                .text_size(px(12.))
                .text_color(colors.muted)
                .child(detail),
        )
}

fn path_label(path: &std::path::Path) -> String {
    // GPUI wraps shaped text at a glyph boundary when no word break fits.
    // Keep the label intact so shaping sees combining marks in context.
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
#[test]
fn draft_path_label_preserves_unicode_and_long_components() {
    let original = format!("C:\\Черновики\\e\u{0301}\\{}", "д".repeat(180));
    assert_eq!(path_label(std::path::Path::new(&original)), original);
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.publish_automation(window);
        let language = self.language;
        let text = |ru, en| language.text(ru, en);
        let mut colors = Colors::standard(window.appearance());
        if let Some(c) = cx.try_global::<super::contrast::Contrast>() {
            colors.base = rgb(c.surface).into();
            colors.card = colors.base;
            colors.ink = rgb(c.text).into();
            colors.muted = colors.ink;
            colors.stroke = colors.ink;
            colors.hover = colors.base;
            colors.pressed = colors.base;
            colors.disabled = rgb(c.disabled).into();
            colors.contrast = true;
        }
        let path = self.folder.path().map(path_label);
        let count = self.folder.count();
        let trash = self.presentation(FolderCommand::RequestClear);
        let folder_title = text("Папка черновиков", "Draft folder");
        let folder_info = div()
            .flex()
            .flex_col()
            .min_w_0()
            .flex_1()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(folder_title))
            .children(path.map(|label| {
                div()
                    .whitespace_normal()
                    .text_size(px(12.))
                    .text_color(colors.muted)
                    .child(label)
            }));
        let actions = div()
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .child(self.button(FolderCommand::Choose, colors, cx))
            .child(self.button(FolderCommand::Disable, colors, cx));
        let card = div()
            .rounded(px(8.))
            .border_1()
            .border_color(colors.stroke)
            .bg(colors.card)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(10.))
                    .py(px(9.))
                    .child(
                        svg()
                            .path("folder.svg")
                            .size(px(24.))
                            .flex_none()
                            .text_color(colors.ink),
                    )
                    .child(folder_info)
                    .child(actions),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .px(px(10.))
                    .h(px(40.))
                    .border_t_1()
                    .border_color(colors.stroke)
                    .text_size(px(12.))
                    .text_color(colors.muted)
                    .children(count.map(|n| format!("{}: {n}", text("Черновиков", "Drafts"))))
                    .child(
                        div()
                            .id(trash.id)
                            .when(trash.enabled, |e| {
                                e.track_focus(&self.trash)
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(colors.card)
                                    .focus(move |e| e.border_color(colors.ink))
                                    .hover(move |e| e.bg(colors.hover))
                                    .on_click(cx.listener(|v, event, w, cx| {
                                        if matches!(event, gpui::ClickEvent::Mouse(_)) {
                                            v.invoke(FolderCommand::RequestClear, w, cx)
                                        }
                                    }))
                            })
                            .ml_auto()
                            .size(px(36.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(svg().path("delete.svg").size(px(24.)).text_color(
                                if trash.enabled {
                                    colors.ink
                                } else {
                                    colors.disabled
                                },
                            ))
                            .child(automation_geometry(
                                self.trash_bounds.clone(),
                                px(0.),
                                self.automation_client_size,
                            ))
                            .tooltip(move |_, cx: &mut App| {
                                cx.new(|_| TrashTooltip(trash.name, colors)).into()
                            }),
                    ),
            );

        let width = (f32::from(window.viewport_size().width) - 34.).max(1.);
        let cols = columns(width);
        let tile_width = (width - 8. * (cols - 1) as f32) / cols as f32;
        let rows = self
            .folder
            .tiles()
            .chunks(cols)
            .enumerate()
            .map(|(row, tiles)| {
                div()
                    .flex()
                    .flex_none()
                    .gap(px(8.))
                    .children(tiles.iter().enumerate().map(|(col, t)| {
                        let index = row * cols + col;
                        let path = t.path.clone();
                        div()
                            .id(("draft", index))
                            .track_focus(&self.tiles[index])
                            .flex_none()
                            .flex()
                            .flex_col()
                            .w(px(tile_width))
                            .p(px(4.))
                            .border_1()
                            .rounded(px(6.))
                            .border_color(colors.stroke)
                            .bg(colors.card)
                            .hover(move |e| e.bg(colors.hover))
                            .focus(move |e| e.border_2().border_color(colors.ink))
                            .child(
                                gpui::img(t.image.clone())
                                    .object_fit(gpui::ObjectFit::Contain)
                                    .w_full()
                                    .h(px((tile_width - 10.).max(1.) * 9. / 16.))
                                    .bg(rgb(0x101726)),
                            )
                            .child(
                                div().text_size(px(11.)).child(
                                    path.file_name()
                                        .unwrap_or_default()
                                        .to_string_lossy()
                                        .into_owned(),
                                ),
                            )
                            .on_click(cx.listener(move |v, event, w, cx| {
                                if matches!(event, gpui::ClickEvent::Mouse(_))
                                    && v.confirmation.is_none()
                                {
                                    if let Some(command) = v.folder.open_tile(index, Some(&path)) { v.submit(command, w, cx); }
                                }
                            }))
                    }))
            });
        div()
            .id("settings")
            .size_full()
            .flex()
            .flex_col()
            .font_family("Segoe UI")
            .text_size(px(15.))
            .text_color(colors.ink)
            .bg(colors.base)
            .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.modifiers.control || key.modifiers.alt || key.modifiers.platform {
                    return;
                }
                if view.confirmation.is_some() {
                    match key.key.as_str() {
                        "tab" => window.focus(if view.cancel.is_focused(window) { &view.confirm } else { &view.cancel }),
                        "escape" => view.answer(false,window,cx),
                        "enter" | "space" if !event.is_held => view.answer(view.confirm.is_focused(window),window,cx),
                        _ => return,
                    }
                } else if key.key == "tab" {
                    if key.modifiers.shift {
                        window.focus_prev();
                    } else {
                        window.focus_next();
                    }
                    view.publish_automation(window);
                    if let Some(i) = view.tiles.iter().position(|h| h.is_focused(window)) {view.scroll.scroll_to_item(view.row_offset() + i / columns(f32::from(window.viewport_size().width)-34.));} else { view.scroll.scroll_to_item(1); }
                    cx.notify();
                } else if matches!(key.key.as_str(), "enter" | "space") {
                    let command = if view.choose.is_focused(window) {
                        FolderCommand::Choose
                    } else if view.disable.is_focused(window) {
                        FolderCommand::Disable
                    } else if view.trash.is_focused(window) { FolderCommand::RequestClear
                    } else if let Some(i) = view.tiles.iter().position(|h| h.is_focused(window)) {
                        if !event.is_held {if let Some(command) = view.folder.open_tile(i, None) { view.submit(command,window,cx); }} window.prevent_default();cx.stop_propagation();return;
                    } else {return};
                    if !event.is_held {
                        view.invoke(command, window, cx);
                    }
                } else {
                    return;
                }
                window.prevent_default();
                cx.stop_propagation();
            }))
            .child(
                div()
                    .flex()
                    .h(px(38.))
                    .flex_none()
                    .items_center()
                    .px(px(14.))
                    .border_b_1()
                    .border_color(colors.stroke)
                    .text_size(px(13.))
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .window_control_area(WindowControlArea::Drag)
                            .child(text("Настройки", "Settings")),
                    )
                    .children(
                        [
                            ("min", "−", WindowControlArea::Min),
                            ("max", "□", WindowControlArea::Max),
                            ("close", "×", WindowControlArea::Close),
                        ]
                        .into_iter()
                        .map(|(id, glyph, area)| {
                            div()
                                .id(id)
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(30.))
                                .window_control_area(area)
                                .hover(move |e| {
                                    if colors.contrast {
                                        e.underline()
                                    } else {
                                        e.bg(colors.hover)
                                    }
                                })
                                .child(glyph)
                        }),
                    ),
            )
            .child(
                div()
                    .id("settings-content")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .px(px(17.))
                    .py(px(15.))
                    .when(self.confirmation.is_none(), |content| content
                    .child(section(text("Черновики", "Drafts")))
                    .child(card)
                    .when_some(self.error, |e, kind| {
                        e.child(notice(
                            match self.operation { Operation::Open => text("Не удалось открыть черновик", "Couldn’t open the draft"), Operation::Clear => text("Не удалось удалить черновики", "Couldn’t delete the drafts"), _ => text("Не удалось сохранить настройки", "Couldn’t save settings") },
                            if matches!(self.operation,Operation::Open) { text("Проверьте доступ к файлу и приложение для изображений.", "Check file access and the default image app.") } else if matches!(self.operation,Operation::Clear) {text("Проверьте список и доступ к файлам, затем повторите.","Check the list and file permissions, then try again.")} else if kind == io::ErrorKind::InvalidInput {
                                text("Выберите папку вне служебного каталога Highlight. Предыдущий выбор не изменён.", "Choose a folder outside Highlight’s state directory. Your previous selection hasn’t changed.")
                            } else if kind == io::ErrorKind::PermissionDenied {
                                text(
                                    "Проверьте доступ к папке настроек и повторите.",
                                    "Check permissions for the settings folder and try again.",
                                )
                            } else {
                                text(
                                    "Проверьте папку настроек и повторите.",
                                    "Check the settings folder and try again.",
                                )
                            },
                            colors,
                        ))
                    })
                    .child(
                        div()
                            .mt(px(6.))
                            .child(section(text("Предпросмотр", "Preview"))),
                    )
                    .when(count == Some(0), |e| {
                        e.child(
                            div()
                                .p(px(10.))
                                .rounded(px(6.))
                                .border_1()
                                .border_dashed()
                                .border_color(colors.stroke)
                                .text_size(px(12.))
                                .text_color(colors.muted)
                                .child(text("Черновиков пока нет", "No drafts yet")),
                        )
                    })
                    .when(matches!(self.folder, DraftFolder::Disabled), |e| {
                        e.child(notice(
                            text("Папка отключена", "Draft folder disabled"),
                            text("Черновики не сохраняются.", "Drafts aren’t saved."),
                            colors,
                        ))
                    })
                    .when_some(
                        match &self.folder {
                            DraftFolder::Unavailable(_, kind) | DraftFolder::SettingUnreadable(kind) => Some(*kind),
                            _ => None,
                        },
                        |e, kind| {
                            e.child(notice(
                                if matches!(self.folder, DraftFolder::SettingUnreadable(_)) {
                                    text("Не удалось прочитать путь папки", "Couldn’t read the saved folder path")
                                } else {
                                    text("Не удалось открыть папку", "Couldn’t open the folder")
                                },
                                if kind == io::ErrorKind::NotFound {
                                    text(
                                        "Папка не найдена. Выберите другую папку.",
                                        "The folder wasn’t found. Choose another folder.",
                                    )
                                } else {
                                    text(
                                        "Проверьте доступ или выберите другую папку.",
                                        "Check permissions or choose another folder.",
                                    )
                                },
                                colors,
                            ))
                        },
                    )
                    .children(rows))
                    .when_some(self.confirmation.as_ref(), |e,(folder,paths)| e.child(section(text("Удалить все черновики?", "Delete all drafts?")))
                        .child(format!("{}: {}",text("Черновиков", "Drafts"),paths.len())).child(format!("{} {}",text("Папка:","Folder:"),path_label(folder)))
                        .child(div().flex().gap(px(8.)).children([(true,"confirm",text("Удалить","Delete"),&self.confirm),(false,"cancel",text("Отмена","Cancel"),&self.cancel)].into_iter().map(|(yes,id,label,focus)|div().id(id).track_focus(focus).border_1().rounded(px(4.)).px(px(8.)).bg(colors.card).border_color(colors.stroke).focus(move |e|e.border_color(colors.ink)).hover(move |e|e.bg(colors.hover)).child(label).on_click(cx.listener(move |v,event,w,cx|if matches!(event,gpui::ClickEvent::Mouse(_)){v.answer(yes,w,cx)}))))))
            )
    }
}

struct TrashTooltip(&'static str, Colors);

impl Render for TrashTooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .p(px(6.))
            .rounded(px(4.))
            .border_1()
            .border_color(self.1.stroke)
            .bg(self.1.card)
            .text_color(self.1.ink)
            .child(self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_consumes_without_dispatch_and_delete_requires_a_fresh_snapshot() {
        let folder = PathBuf::from("selected");
        let paths = vec![folder.join("2.bmp"), folder.join("1.bmp")];
        let snapshot = Some((folder.clone(), paths.clone()));
        let mut pending = snapshot.clone();
        assert!(resolve_confirmation(&mut pending, false).is_none());
        assert!(resolve_confirmation(&mut pending, true).is_none());
        pending = snapshot;
        assert!(
            matches!(resolve_confirmation(&mut pending,true),Some(SettingsCommand::Clear(f,p)) if f==folder && p==paths)
        );
        assert!(resolve_confirmation(&mut pending, true).is_none());
    }
    #[test]
    fn count_distinguishes_empty_nonempty_disabled_and_unavailable() {
        let p = PathBuf::from(r"C:\Drafts");
        assert_eq!(DraftFolder::Available(p.clone(), vec![]).count(), Some(0));
        let tiles = ["first.bmp", "other.bmp"].map(|name| DraftTile {
            path: p.join(name),
            image: std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Bmp, vec![])),
        });
        let folder = DraftFolder::Available(p.clone(), tiles.into());
        assert_eq!(folder.count(), Some(2));
        let second = p.join("other.bmp");
        for expected in [Some(second.as_path()), None] {
            assert!(matches!(folder.open_tile(1, expected), Some(SettingsCommand::Open(selected)) if selected == second && selected.is_absolute()));
        }
        assert!(folder.open_tile(1, Some(&p.join("first.bmp"))).is_none());
        assert_eq!(
            folder.snapshot(),
            Some((p.clone(), vec![p.join("first.bmp"), p.join("other.bmp")]))
        );
        assert!(
            DraftFolder::Available(p.clone(), vec![])
                .snapshot()
                .is_none()
        );
        assert_eq!([235., 236., 370., 371.].map(columns), [1, 2, 2, 3]);
        assert_eq!(DraftFolder::Disabled.count(), None);
        let unreadable = DraftFolder::SettingUnreadable(io::ErrorKind::PermissionDenied);
        assert!(unreadable.path().is_none());
        assert_eq!(unreadable.count(), None);
        assert_eq!(
            DraftFolder::Unavailable(p, io::ErrorKind::NotFound).count(),
            None
        );
    }
}
