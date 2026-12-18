use std::{io, path::PathBuf};

use gpui::{
    Context, Div, FocusHandle, FontWeight, Hsla, PathBuilder, PathStyle, Render, ScrollHandle,
    Stateful, Window, WindowAppearance, WindowControlArea, canvas, div, point, prelude::*, px, rgb,
    svg,
};
use lyon_tessellation::{LineCap, LineJoin, StrokeOptions};

use super::automation_geometry::{AutomationBounds, AutomationClientSize, automation_geometry};

#[path = "settings_capture.rs"]
mod capture;
pub(crate) use capture::{CaptureCard, CaptureSnapshot};
#[path = "settings_gallery.rs"]
mod gallery;
pub(crate) use gallery::LoadGalleryPage;
#[cfg(test)]
pub(crate) use gallery::check_visible_page;

#[derive(Clone, Copy)]
pub(crate) struct Language(pub(crate) bool);

impl Language {
    pub(crate) fn text(self, ru: &'static str, en: &'static str) -> &'static str {
        if self.0 { ru } else { en }
    }
}

#[cfg(test)]
#[path = "gallery_resize_test.rs"]
mod gallery_resize_test;

pub(crate) struct DraftTile {
    pub(crate) path: PathBuf,
    pub(crate) image: std::sync::Arc<gpui::Image>,
}
pub(crate) enum SettingsCommand {
    Choose,
    Disable,
    Open(PathBuf),
    Clear(PathBuf, Vec<PathBuf>),
    Capture(bool),
}
#[derive(Clone, Copy)]
enum Operation {
    Folder,
    Open,
    Clear,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CommandFailure {
    Changed,
    Partial(io::ErrorKind),
    Viewer,
    Dispatch,
    Io(io::ErrorKind),
}

impl Operation {
    fn error_copy(self, failure: CommandFailure, language: Language) -> (&'static str, &'static str) {
        use io::ErrorKind::*;
        use CommandFailure::*;
        let t = |ru, en| language.text(ru, en);
        let title = match self {
            Self::Open => t("Не удалось открыть черновик", "Couldn’t open the draft"),
            Self::Clear => t("Не удалось удалить черновики", "Couldn’t delete drafts"),
            Self::Folder => t("Не удалось сохранить настройки", "Couldn’t save settings"),
        };
        let detail = match (self, failure) {
            (_, Dispatch) => t("Команда недоступна. Снова откройте настройки и повторите.", "The command is unavailable. Reopen Settings and try again."),
            (_, Changed) => t("Список черновиков изменился. Проверьте его и повторите.", "The draft list changed. Review it and try again."),
            (_, Partial(PermissionDenied)) => t("Очистка выполнена частично: доступ запрещён. Проверьте разрешения и оставшиеся файлы.", "Cleanup was incomplete: access was denied. Check permissions and the remaining files."),
            (_, Partial(ResourceBusy)) => t("Очистка выполнена частично: файл занят. Закройте его и проверьте оставшиеся файлы.", "Cleanup was incomplete: a file is in use. Close it and review the remaining files."),
            (_, Partial(NotFound)) => t("Очистка выполнена частично: файл не найден. Проверьте оставшиеся файлы.", "Cleanup was incomplete: a file wasn’t found. Review the remaining files."),
            (_, Partial(StorageFull)) => t("Очистка выполнена частично: на диске нет места. Освободите место и проверьте оставшиеся файлы.", "Cleanup was incomplete: the drive is full. Free up space and review the remaining files."),
            (_, Partial(_)) => t("Не все файлы удалось удалить. Проверьте оставшиеся файлы и повторите.", "Some files couldn’t be deleted. Review the remaining files and try again."),
            (_, Viewer) => t("Windows не удалось открыть файл. Проверьте приложение по умолчанию.", "Windows couldn’t open the file. Check the default app."),
            (_, Io(PermissionDenied)) => t("Доступ запрещён. Проверьте разрешения и повторите.", "Access was denied. Check permissions and try again."),
            (_, Io(StorageFull)) => t("На диске нет свободного места. Освободите место и повторите.", "The drive is full. Free up space and try again."),
            (_, Io(ResourceBusy)) => t("Файл занят. Закройте его и повторите.", "The file is in use. Close it and try again."),
            (_, Io(NotFound)) => t("Файл или папка не найдены. Проверьте путь и повторите.", "The file or folder wasn’t found. Check the path and try again."),
            (Self::Open, Io(InvalidData)) => t("Не удалось подтвердить подлинность черновика. Проверьте исходный файл.", "The draft couldn’t be verified. Check the original file."),
            (Self::Open, Io(_)) => t("Не удалось прочитать черновик. Проверьте доступ к файлу.", "The draft couldn’t be read. Check file access."),
            (Self::Clear, Io(InvalidData)) => t("Не удалось проверить черновики. Проверьте папку и повторите.", "The drafts couldn’t be verified. Check the folder and try again."),
            (Self::Clear, Io(_)) => t("Файлы недоступны для удаления. Проверьте папку и повторите.", "Files are unavailable for deletion. Check the folder and try again."),
            (Self::Folder, Io(InvalidInput)) => t("Папка не подходит. Выберите локальную папку вне служебного каталога Highlight.", "This folder can’t be used. Choose a local folder outside Highlight’s state directory."),
            (Self::Folder, Io(InvalidData | NotADirectory)) => t("Не удалось проверить настройки. Убедитесь, что settings — папка, а draft-folder.bin — обычный файл.", "Settings couldn’t be verified. Check that settings is a folder and draft-folder.bin is a regular file."),
            (Self::Folder, Io(_)) => t("Не удалось записать настройку. Проверьте папку настроек и повторите.", "The setting couldn’t be written. Check the settings folder and try again."),
        };
        (title, detail)
    }
}

fn begin_confirmation(folder: &DraftFolder, trash_hovered: &mut bool) -> Option<(PathBuf, Vec<PathBuf>)> {
    let snapshot = folder.snapshot()?;
    // The confirmation replaces the entire card, so the trash button may
    // never receive a hover-exit event before it is mounted again.
    *trash_hovered = false;
    Some(snapshot)
}
fn resolve_confirmation(
    snapshot: &mut Option<(PathBuf, Vec<PathBuf>)>,
    delete: bool,
) -> Option<SettingsCommand> {
    let (folder, paths) = snapshot.take()?;
    delete.then_some(SettingsCommand::Clear(folder, paths))
}
// Approved G1 viewport. The grid breakpoints below are content widths.
pub(crate) const MIN_SETTINGS_WIDTH: f32 = 264.;

fn columns(width: f32) -> usize {
    if width <= 235. {
        1
    } else if width <= 370. {
        2
    } else {
        3
    }
}

fn tile_layout(viewport: f32) -> (usize, f32) {
    let width = (viewport - 34.).max(1.);
    let cols = columns(width);
    (cols, (width - 8. * (cols - 1) as f32) / cols as f32)
}

pub(crate) fn preview_pixels(viewport: f32, dpi_scale: f32) -> [u32; 2] {
    let width = (tile_layout(viewport).1 - 10.).max(1.) * dpi_scale;
    [width.round().max(1.) as u32, (width * 9. / 16.).ceil().max(1.) as u32]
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
    error: Option<CommandFailure>,
    busy: bool,
    trash: FocusHandle,
    trash_hovered: bool,
    cancel: FocusHandle,
    confirm: FocusHandle,
    tiles: Vec<FocusHandle>,
    confirmation: Option<(PathBuf, Vec<PathBuf>)>,
    reveal_confirmation_focus: bool,
    operation: Operation,
    choose: FocusHandle,
    disable: FocusHandle,
    caption_focus: [FocusHandle; 3],
    caption_action: fn(&Window, CaptionAction),
    gallery: Option<gallery::GalleryPreview>,
    scroll: ScrollHandle,
    capture_viewport: Option<gpui::Size<gpui::Pixels>>,
    dispatch: fn(SettingsCommand) -> bool,
    update_automation: Box<dyn Fn([AutomationButton; 3])>,
    automation_client_size: AutomationClientSize,
    choose_bounds: AutomationBounds,
    disable_bounds: AutomationBounds,
    trash_bounds: AutomationBounds,
    pub(crate) capture: Option<CaptureCard>,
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
        let choose = cx.focus_handle().tab_stop(true).tab_index(4);
        let disable = cx.focus_handle().tab_stop(true).tab_index(5);
        window.focus(&choose);
        Self {
            trash: cx.focus_handle().tab_stop(true).tab_index(6),
            trash_hovered: false,
            cancel: cx.focus_handle(),
            confirm: cx.focus_handle(),
            tiles: Self::handles(&folder, cx),
            confirmation: None,
            reveal_confirmation_focus: false,
            capture_viewport: None,
            operation: Operation::Folder,
            language,
            folder,
            error: None,
            busy: false,
            choose,
            disable,
            caption_focus: [1, 2, 3].map(|index| cx.focus_handle().tab_stop(true).tab_index(index)),
            caption_action: |_, _| {},
            gallery: None,
            scroll: ScrollHandle::new(),
            dispatch,
            update_automation,
            automation_client_size,
            choose_bounds: Default::default(),
            disable_bounds: Default::default(),
            trash_bounds: Default::default(),
            capture: None,
        }
    }

    pub(crate) fn with_caption_action(mut self, action: fn(&Window, CaptionAction)) -> Self {
        self.caption_action = action;
        self
    }

    pub(crate) fn with_gallery_loader(mut self, loader: LoadGalleryPage, budget: usize) -> Self {
        self.gallery = Some(gallery::GalleryPreview::new(loader, budget));
        self
    }

    fn handles(folder: &DraftFolder, cx: &Context<Self>) -> Vec<FocusHandle> {
        folder
            .tiles()
            .iter()
            .enumerate()
            .map(|(index, _)| {
                cx.focus_handle()
                    .tab_stop(true)
                    .tab_index(7 + index as isize)
            })
            .collect()
    }
    fn replace(&mut self, folder: DraftFolder, window: &mut Window, cx: &Context<Self>) {
        // An asynchronous folder snapshot can move the capture section.
        self.capture_viewport = None;
        if let Some(gallery) = &mut self.gallery {
            gallery.invalidate();
        }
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
            self.reveal_confirmation_focus = false;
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
        result: Result<(), CommandFailure>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.error = result.err();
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
        if let Some(card) = &self.capture {
            card.snapshot(self.language, window, self.confirmation.is_none(), self.busy);
        }
        (self.update_automation)(self.automation_buttons(window));
    }

    pub(crate) fn sync_capture(&mut self, state: (bool, bool, Option<bool>), result: bool, window: &mut Window, cx: &mut Context<Self>) {
        if result { self.busy = false; }
        if let Some(card) = &mut self.capture {
            card.sync(state, result, window);
            if result || state.2.is_some() {
                self.capture_viewport = None;
            }
            self.publish_automation(window);
            cx.notify();
        }
    }

    pub(crate) fn capture_request(&mut self, retry: bool, window: &Window, cx: &mut Context<Self>) {
        if self.confirmation.is_none()
            && let Some(command) = self.capture.as_ref().and_then(|card| card.command(retry))
        {
            self.submit(command, window, cx);
        }
    }

    pub(crate) fn focus_capture(&mut self, retry: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.busy || self.confirmation.is_some() { return false; }
        let Some(focus) = self.capture.as_ref().and_then(|card| card.focus_target(retry)) else {
            return false;
        };
        window.focus(focus);
        self.capture_viewport = None;
        self.publish_automation(window);
        cx.notify();
        focus.is_focused(window)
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
                self.confirmation = begin_confirmation(&self.folder, &mut self.trash_hovered);
                if self.confirmation.is_none() { return; }
                self.scroll.scroll_to_item(0);
                self.focus_confirmation(false, window, cx);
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
            self.error = Some(CommandFailure::Dispatch);
            self.publish_automation(window);
        }
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn fixture_confirmation_focus(&self, window: &Window) -> Option<(bool, bool)> {
        self.confirmation.as_ref().map(|_| (self.cancel.is_focused(window), self.confirm.is_focused(window)))
    }

    fn focus_confirmation(&mut self, delete: bool, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(if delete { &self.confirm } else { &self.cancel });
        self.reveal_confirmation_focus = true;
        cx.notify();
    }

    fn confirmation_card(&self, folder: &std::path::Path, paths: &[PathBuf], colors: Colors,
        window: &Window, cx: &mut Context<Self>, reveal: bool) -> Div {
        let text = |ru, en| self.language.text(ru, en);
        let focus_color = colors.focus(window);
        let actions = div().flex().flex_wrap().justify_end().gap(px(6.)).children([
            (true, "confirm", text("Удалить", "Delete"), &self.confirm),
            (false, "cancel", text("Отмена", "Cancel"), &self.cancel),
        ].into_iter().map(|(yes, id, label, focus)| {
            div().id(id).track_focus(focus).relative().flex_none()
                .px(px(9.)).py(px(4.)).text_size(px(12.))
                .rounded(px(5.)).border_1().border_color(colors.stroke).bg(colors.card)
                .hover(move |style| style.bg(colors.hover))
                .active(move |style| colors.pressed_style(style))
                .when(focus.is_focused(window), |button| button.child(focus_outline(focus_color)))
                .child(label)
                .on_click(cx.listener(move |view, event, w, cx| {
                    if matches!(event, gpui::ClickEvent::Mouse(_)) { view.answer(yes, w, cx); }
                }))
        }));
        #[cfg(test)]
        let buttons = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let actions = if reveal || cfg!(test) {
            let scroll = self.scroll.clone();
            let (confirm, cancel) = (self.confirm.clone(), self.cancel.clone());
            #[cfg(test)]
            let measured = buttons.clone();
            actions.on_children_prepainted(move |bounds, window, _| {
                if reveal {
                    let target = if confirm.is_focused(window) { Some((0, &confirm)) }
                        else if cancel.is_focused(window) { Some((1, &cancel)) } else { None };
                    if let Some((index, focus)) = target && let Some(button) = bounds.get(index) {
                        let clip = window.content_mask().bounds;
                        let shift = if button.size.height > clip.size.height || button.top() < clip.top() {
                            clip.top() - button.top()
                        } else if button.bottom() > clip.bottom() {
                            clip.bottom() - button.bottom()
                        } else { px(0.) };
                        let current = scroll.offset();
                        let y = (current.y + shift).max(-scroll.max_offset().height).min(px(0.));
                        if shift != px(0.) && y != current.y {
                            let (scroll, focus) = (scroll.clone(), focus.clone());
                            window.on_next_frame(move |window, _| {
                                // Ignore a dismissed dialog, changed focus or intervening manual scroll.
                                if focus.is_focused(window) && scroll.offset() == current {
                                    scroll.set_offset(gpui::point(current.x, y));
                                    window.refresh();
                                }
                            });
                        }
                    }
                }
                #[cfg(test)]
                { measured.replace(bounds); }
            })
        } else { actions };
        let card = div().flex().flex_col().flex_none().min_w_0().gap(px(6.))
            .rounded(px(8.)).border_1().border_color(colors.stroke).bg(colors.card).p(px(11.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(text("Удалить все черновики?", "Delete all drafts?")))
            .children(confirmation_rows(self.language, folder, paths).map(|row| {
                div().min_w_0().whitespace_normal().child(row)
            }))
            .child(actions);
        #[cfg(test)]
        {
            let rows = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            let inner = rows.clone();
            let card = card.on_children_prepainted(move |bounds, _, _| { inner.replace(bounds); });
            let (cancel, confirm) = (self.cancel.clone(), self.confirm.clone());
            return div().flex_none().child(card).on_children_prepainted(move |bounds, window, _| {
                if let [card] = bounds.as_slice() {
                    CONFIRMATION_LAYOUT.replace(Some(ConfirmationLayout {
                        card: *card, rows: rows.borrow().clone(), buttons: buttons.borrow().clone(),
                        clip: window.content_mask().bounds, focus: (cancel.is_focused(window), confirm.is_focused(window)),
                    }));
                }
            });
        }
        #[cfg(not(test))]
        card
    }

    fn row_offset(&self) -> usize {
        3 + usize::from(self.error.is_some())
    }
    fn answer(&mut self, yes: bool, w: &mut Window, cx: &mut Context<Self>) {
        let command = resolve_confirmation(&mut self.confirmation, yes);
        self.reveal_confirmation_focus = false;
        w.focus(&self.trash);
        if let Some(command) = command {
            self.submit(command, w, cx);
        }
        self.publish_automation(w);
        cx.notify();
    }
    fn button(&self, command: FolderCommand, colors: Colors, window: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let FolderButton { id, name, enabled } = self.presentation(command);
        let focus = match command {
            FolderCommand::Choose => &self.choose,
            FolderCommand::Disable => &self.disable,
            FolderCommand::RequestClear => &self.trash,
        };
        div()
            .id(id)
            .relative()
            .flex_none()
            .px(px(8.))
            .py(px(4.))
            .text_size(px(12.))
            .rounded(px(5.))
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
                    .active(move |e| colors.pressed_style(e))
                    .when(focus.is_focused(window), |e| e.child(focus_outline(colors.focus(window))))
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

// Paint inside the outer edge of the one-DIP border without moving content.
fn focus_outline(color: Hsla) -> Div {
    div().absolute().top(px(-1.)).right(px(-1.)).bottom(px(-1.)).left(px(-1.))
        .rounded(px(5.)).border_2().border_color(color)
}

const TILE_GROUP: &str = "draft-tile";

// GPUI clips children to rectangles. Cover just the corners of the 16:9
// viewport, not those of a portrait or panorama fitted inside it. The inner
// edge of this border is flush with the viewport and has radius 5 - 2 = 3 DIP.
fn preview_frame(colors: Colors, busy: bool) -> Stateful<Div> {
    let inset = px(-2.);
    div().id("preview-frame").absolute()
        .top(inset).right(inset).bottom(inset).left(inset)
        .rounded(px(5.)).border_2().border_color(colors.card)
        .when(!busy, |frame| frame.group_hover(TILE_GROUP, |style| style.border_color(colors.hover)))
        .when(!busy && !colors.contrast, |frame| {
            frame.group_active(TILE_GROUP, |style| style.border_color(colors.pressed))
        })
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
    fn focus(self, window: &Window) -> Hsla {
        let dark = matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
        if self.contrast { self.ink } else { rgb(if dark { 0xffffff } else { 0x111111 }).into() }
    }

    fn pressed_style(self, style: gpui::StyleRefinement) -> gpui::StyleRefinement {
        if self.contrast { style.border_color(self.ink).border_dashed() } else { style.bg(self.pressed) }
    }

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CaptionGlyph {
    Minimize,
    Maximize,
    Restore,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CaptionAction {
    Minimize,
    ToggleMaximize,
    Close,
}

impl CaptionAction {
    const ORDER: [Self; 3] = [Self::Minimize, Self::ToggleMaximize, Self::Close];
}

type CaptionOutline = (&'static [(f32, f32)], bool);

impl CaptionGlyph {
    // The SVG paths of the approved r3 settings header, in a 16 DIP viewbox.
    fn outlines(self) -> &'static [CaptionOutline] {
        match self {
            Self::Minimize => &[(&[(1.75, 8.), (14.25, 8.)], false)],
            Self::Maximize => &[(&[(1.75, 1.75), (14.25, 1.75), (14.25, 14.25), (1.75, 14.25)], true)],
            Self::Restore => &[
                (&[(5., 4.5), (5., 2.), (14., 2.), (14., 11.), (11.5, 11.)], false),
                (&[(2., 5.), (11., 5.), (11., 14.), (2., 14.)], true),
            ],
            Self::Close => &[(&[(2., 2.), (14., 14.)], false), (&[(14., 2.), (2., 14.)], false)],
        }
    }
}

fn caption_controls(maximized: bool) -> [(&'static str, CaptionGlyph, WindowControlArea); 3] {
    use CaptionGlyph::*;
    [
        ("min", Minimize, WindowControlArea::Min),
        ("max", if maximized { Restore } else { Maximize }, WindowControlArea::Max),
        ("close", Close, WindowControlArea::Close),
    ]
}

fn caption_glyph(glyph: CaptionGlyph) -> impl IntoElement {
    canvas(|_, _, _| (), move |bounds, (), window, _| {
        let stroke = StrokeOptions::default()
            .with_line_width(1.5)
            .with_line_cap(LineCap::Round)
            .with_line_join(LineJoin::Round);
        let mut path = PathBuilder::stroke(px(1.5)).with_style(PathStyle::Stroke(stroke));
        for &(vertices, closed) in glyph.outlines() {
            let vertices: Vec<_> = vertices.iter().map(|&(x, y)| bounds.origin + point(px(x), px(y))).collect();
            path.add_polygon(&vertices, closed);
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, window.text_style().color);
        }
    }).size(px(16.))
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
#[derive(Clone, Debug)]
pub(crate) struct ConfirmationLayout {
    pub rows: Vec<gpui::Bounds<gpui::Pixels>>,
    pub buttons: Vec<gpui::Bounds<gpui::Pixels>>,
    pub card: gpui::Bounds<gpui::Pixels>,
    pub clip: gpui::Bounds<gpui::Pixels>,
    pub focus: (bool, bool),
}

#[cfg(test)]
thread_local! {
    pub(crate) static CONFIRMATION_LAYOUT: std::cell::RefCell<Option<ConfirmationLayout>> = const { std::cell::RefCell::new(None) };
}

fn confirmation_rows(language: Language, folder: &std::path::Path, paths: &[PathBuf]) -> [String; 2] {
    [
        format!("{} {}", language.text("Папка:", "Folder:"), path_label(folder)),
        format!("{}: {}", language.text("Количество черновиков", "Draft count"), paths.len()),
    ]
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
        let reveal_confirmation_focus = std::mem::take(&mut self.reveal_confirmation_focus);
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
        let focus_color = colors.focus(window);
        let narrow = window.viewport_size().width <= px(440.);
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
            .flex_none()
            .when(narrow, |e| e.w_full().justify_end())
            .gap(px(6.))
            .child(self.button(FolderCommand::Choose, colors, window, cx))
            .child(self.button(FolderCommand::Disable, colors, window, cx));
        let folder_row = div().flex().items_center().gap(px(8.)).min_w_0()
            .when(narrow, |e| e.w_full()).when(!narrow, |e| e.flex_1())
            .child(svg().path("folder.svg").size(px(24.)).flex_none().text_color(colors.ink))
            .child(folder_info);
        let header = div().flex().items_center().gap(px(8.)).px(px(10.)).py(px(9.))
            .when(narrow, |e| e.flex_col()).child(folder_row).child(actions);
        #[cfg(test)]
        let header = header.on_children_prepainted(|bounds, _, _| {
            gallery_resize_test::FOLDER_ROWS.replace(bounds.to_vec());
        });
        let card = div()
            .flex_none()
            .rounded(px(8.))
            .border_1()
            .border_color(colors.stroke)
            .bg(colors.card)
            .child(header)
            .child(
                div()
                    .relative()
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
                            .relative()
                            .rounded(px(5.))
                            .border_1()
                            .border_color(colors.card)
                            .when(trash.enabled, |e| {
                                e.track_focus(&self.trash)
                                    .hover(move |e| e.bg(colors.hover))
                                    .active(move |e| colors.pressed_style(e))
                                    .when(self.trash.is_focused(window), |e| e.child(focus_outline(focus_color)))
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
                                px(1.),
                                self.automation_client_size,
                            ))
                            .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
                                view.trash_hovered = *hovered && view.confirmation.is_none();
                                cx.notify();
                            })),
                    )
                    .when(self.trash_hovered && self.confirmation.is_none(), |footer| {
                        let (width, height) = super::toolbar::Hint(trash.name).size(window);
                        let (right, top) = trash_hint_offsets(height as f32);
                        footer.child(div().absolute().right(px(right)).top(px(top))
                            .w(px(width as f32)).h(px(height as f32))
                            .border_1().border_color(colors.stroke).bg(colors.card).text_color(colors.ink)
                            .rounded(px(5.)).px(px(10.)).py(px(6.)).font_family("Segoe UI")
                            .text_size(px(12.)).line_height(px(16.)).whitespace_nowrap().child(trash.name))
                    }),
            );

        let (cols, tile_width) = tile_layout(window.viewport_size().width.into());
        // Apply once after a focus request or reflow, not on manual scrolling.
        // At minimum height the checkbox and Retry may be a viewport apart.
        if self.capture_viewport.replace(window.viewport_size()) != Some(window.viewport_size())
            && self.confirmation.is_none()
            && let Some(retry) = self.capture.as_ref().and_then(|c| c.active_focus(window))
        {
            if retry {
                self.scroll.scroll_to_bottom();
            } else {
                // Empty and unavailable galleries have one notice instead of rows.
                let rows = self.folder.tiles().len().div_ceil(cols).max(1);
                self.scroll.scroll_to_top_of_item(self.row_offset() + rows);
            }
        }
        let capture_card = self.capture.as_ref().filter(|_| self.confirmation.is_none())
            .map(|card| card.render(self.language, colors, self.automation_client_size, cx, window));
        let rows = self
            .folder
            .tiles()
            .chunks(cols)
            .enumerate()
            .map(|(row, tiles)| {
                let line = div();
                #[cfg(test)]
                let line = line.on_children_prepainted(move |cells, _, _| {
                    if row == 0 { gallery_resize_test::FIRST_ROW.replace(cells.to_vec()); }
                });
                line
                    .flex()
                    .flex_none()
                    .gap(px(8.))
                    .children(tiles.iter().enumerate().map(|(col, t)| {
                        let index = row * cols + col;
                        let path = t.path.clone();
                        let pixels = preview_pixels(window.viewport_size().width.into(), window.scale_factor());
                        let packed = self.gallery.as_ref().and_then(|g| g.packed(&path, pixels));
                        let source = match &self.gallery {
                            Some(gallery) => gallery.get(&path, pixels),
                            None => Some(gpui::ImageSource::Image(t.image.clone())),
                        };
                        let tile = div();
                        #[cfg(test)]
                        let tile = tile.on_children_prepainted(move |children, w, _| {
                            if index == 0 {
                                gallery_resize_test::FIRST_TILE.with_borrow_mut(|tile| *tile = children.to_vec());
                            }
                            if let Some(image) = children.first() {
                                gallery_resize_test::TEST_TILE.set(Some(([image.size.width, image.size.height].map(|v| (f32::from(v)*w.scale_factor()).ceil() as u32), f32::from(w.viewport_size().width))));
                            }
                        });
                        tile.id(("draft", index))
                            .group(TILE_GROUP)
                            .track_focus(&self.tiles[index])
                            .relative()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .w(px(tile_width))
                            .p(px(4.))
                            .border_1()
                            .rounded(px(6.))
                            .border_color(colors.stroke)
                            .bg(colors.card)
                            .when(!self.busy, |e| e.hover(move |e| e.bg(colors.hover))
                                .active(move |e| colors.pressed_style(e)))
                            .child(
                                div().relative()
                                    .when_some(source, |e, source| e.child(gpui::img(source)
                                        .object_fit(gpui::ObjectFit::Contain)
                                        .size_full()))
                                    .when_some(packed, |e, view| e.child(view))
                                    .child(preview_frame(colors, self.busy))
                                    .w_full()
                                    .h(px((tile_width - 10.).max(1.) * 9. / 16.))
                                    .bg(rgb(0x101726)),
                            )
                            .child(
                                div().pt(px(4.)).px(px(2.)).pb(px(1.)).text_size(px(11.)).child(
                                    path.file_name()
                                        .unwrap_or_default()
                                        .to_string_lossy()
                                        .into_owned(),
                                ),
                            )
                            .when(self.tiles[index].is_focused(window), |tile| {
                                // From the padding edge: 1 DIP border, 1 DIP gap, 2 DIP outline.
                                let inset = px(-4.);
                                tile.child(div().absolute()
                                    .top(inset).right(inset).bottom(inset).left(inset)
                                    .rounded(px(9.)).border_2().border_color(focus_color))
                            })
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
                        "tab" => view.focus_confirmation(view.cancel.is_focused(window), window, cx),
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
                    if view.capture.as_ref().and_then(|c| c.active_focus(window)).is_some() {
                        view.capture_viewport = None;
                    } else if let Some(i) = view.tiles.iter().position(|h| h.is_focused(window)) {
                        let (cols, _) = tile_layout(window.viewport_size().width.into());
                        view.scroll.scroll_to_item(view.row_offset() + i / cols);
                    } else {
                        view.scroll.scroll_to_item(1);
                    }
                    cx.notify();
                } else if matches!(key.key.as_str(), "enter" | "space") {
                    if let Some(index) = view.caption_focus.iter().position(|target| target.is_focused(window)) {
                        if !event.is_held { (view.caption_action)(window, CaptionAction::ORDER[index]); }
                        window.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    if let Some(retry) = view.capture.as_ref().and_then(|c| c.active_focus(window)) {
                        if !event.is_held { view.capture_request(retry, window, cx); }
                        window.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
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
                    .pl(px(14.))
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
                    // GPUI 0.2.2 includes the edge of a zero-size focus hitbox.
                    // Place the tab stops above the client mask so that even
                    // their origin cannot consume a native caption MouseDown.
                    .when(self.confirmation.is_none(), |e| {
                        e.children(self.caption_focus.iter().enumerate().map(|(index, focus)| {
                            div().id(("caption-tab", index)).absolute().top(px(-1.)).size(px(0.)).track_focus(focus)
                        }))
                    })
                    .children(
                        caption_controls(window.is_maximized())
                        .into_iter()
                        .enumerate()
                        .map(|(index, (id, glyph, area))| {
                            let close = glyph == CaptionGlyph::Close;
                            let focused = self.confirmation.is_none() && self.caption_focus[index].is_focused(window);
                            div()
                                .id(id)
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_center()
                                .w(px(46.))
                                .h(px(32.))
                                .border_2()
                                .border_color(gpui::transparent_black())
                                .window_control_area(area)
                                .hover(move |e| {
                                    if colors.contrast {
                                        e.border_color(colors.ink)
                                    } else if close {
                                        e.bg(rgb(0xc42b1c)).text_color(rgb(0xffffff))
                                    } else {
                                        e.bg(colors.hover)
                                    }
                                })
                                .active(move |e| {
                                    if colors.contrast {
                                        e.border_color(colors.ink).border_dashed()
                                    } else if close {
                                        e.bg(rgb(0xa12016)).text_color(rgb(0xffffff))
                                    } else {
                                        e.bg(colors.pressed)
                                    }
                                })
                                .when(focused, |e| e.border_color(focus_color))
                                .child(caption_glyph(glyph))
                        }),
                    ),
            )
            .child(
                div()
                    .when_some(self.gallery.as_ref(), |content, preview| {
                        content.on_children_prepainted(gallery::watch_visible_rows(
                            cx.weak_entity(), self.scroll.clone(), self.row_offset(), cols,
                            if self.confirmation.is_none() { self.folder.tiles().len() } else { 0 },
                            preview.retire_epoch(),
                        ))
                    })
                    .id("settings-content")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .px(px(17.))
                    .pt(px(15.))
                    .pb(px(16.))
                    .when(self.confirmation.is_none(), |content| {
                    let content = content.child(section(text("Черновики", "Drafts")))
                    .child(card)
                    .when_some(self.error, |e, failure| {
                        let (title, detail) = self.operation.error_copy(failure, language);
                        e.child(notice(title, detail, colors))
                    })
                    .child(
                        div()
                            .mt(px(4.))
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
                    .children(rows);
                    // Together with the content's 8-DIP gap, this gives K its 12-DIP spacing.
                    if let Some(card) = capture_card { return content.child(card.mt(px(4.))); }
                    content
                    })
                    .when_some(self.confirmation.as_ref(), |content, (folder, paths)| {
                        content.child(self.confirmation_card(folder, paths, colors, window, cx, reveal_confirmation_focus))
                    })
            )
    }
}

fn trash_hint_offsets(height: f32) -> (f32, f32) {
    // Same containing block as the button: 40 DIP minus the top rule.
    (10. + 36. + 6., (40. - 1. - height) / 2.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trash_hint_sits_left_of_the_button_and_centers_in_the_footer() {
        let height = 16. + 2. * (6. + 1.);
        let (right, top) = trash_hint_offsets(height);
        assert_eq!(right - 46., 6.);
        assert_eq!(top + height / 2., 19.5);
        assert!(top > 0. && top + height < 39.);
    }

    #[test]
    fn preview_frame_rounds_only_the_viewport_inside_the_tile_padding() {
        for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
            let colors = Colors::standard(appearance);
            for busy in [false, true] {
                let mut frame = preview_frame(colors, busy);
                let style = frame.style();
                let edges = &style.border_widths;
                let inset = &style.inset;
                let corners = &style.corner_radii;
                assert_eq!([edges.left, edges.top, edges.right, edges.bottom], [Some(px(2.).into()); 4]);
                assert_eq!([inset.left, inset.top, inset.right, inset.bottom], [Some(px(-2.).into()); 4]);
                assert_eq!([corners.top_left, corners.top_right, corners.bottom_right, corners.bottom_left],
                    [Some(px(5.).into()); 4]);
                assert_eq!(style.border_color, Some(colors.card));
            }
        }
        let width = tile_layout(516.).1 - 10.;
        let height = width * 9. / 16.;
        // G3: the edge of the 80x108 portrait lies outside the corner arcs.
        assert!((width - height * 80. / 108.) / 2. > 3.);
        assert!((height - width * 55. / 192.) / 2. > 3.);
    }

    #[test]
    fn gallery_feedback_and_content_breakpoints_match_r3() {
        for (appearance, pressed, hover) in [
            (WindowAppearance::Light, 0xe0e0e0, 0xededed),
            (WindowAppearance::Dark, 0x454545, 0x3b3b3b),
        ] {
            let colors = Colors::standard(appearance);
            let style = colors.pressed_style(gpui::StyleRefinement::default());
            assert_eq!(style.background, gpui::StyleRefinement::default().bg(rgb(pressed)).background);
            assert_eq!(colors.hover, Hsla::from(rgb(hover)));
            let mut ring = focus_outline(colors.ink);
            let edges = &ring.style().border_widths;
            assert_eq!([edges.left, edges.top, edges.right, edges.bottom], [Some(px(2.).into()); 4]);
        }
        assert_eq!([235., 236., 370., 371.].map(columns), [1, 2, 2, 3]);
        assert_eq!(tile_layout(MIN_SETTINGS_WIDTH).0, 1);
    }

    #[test]
    fn caption_uses_restore_outline_without_changing_native_control_areas() {
        let normal = caption_controls(false);
        let maximized = caption_controls(true);
        for (controls, glyphs) in [
            (normal, [CaptionGlyph::Minimize, CaptionGlyph::Maximize, CaptionGlyph::Close]),
            (maximized, [CaptionGlyph::Minimize, CaptionGlyph::Restore, CaptionGlyph::Close]),
        ] {
            assert!(matches!(controls[0], ("min", _, WindowControlArea::Min)));
            assert!(matches!(controls[1], ("max", _, WindowControlArea::Max)));
            assert!(matches!(controls[2], ("close", _, WindowControlArea::Close)));
            assert_eq!(controls.map(|(_, glyph, _)| glyph), glyphs);
            for glyph in glyphs {
                for (points, _) in glyph.outlines() {
                    assert!(points.iter().all(|&(x, y)| (0.75..=15.25).contains(&x) && (0.75..=15.25).contains(&y)));
                }
            }
        }
        assert_eq!(CaptionGlyph::Maximize.outlines().len(), 1);
        assert_eq!(CaptionGlyph::Restore.outlines().len(), 2);
        assert!(!CaptionGlyph::Restore.outlines()[0].1);
        assert!(CaptionGlyph::Restore.outlines()[1].1);
    }

    #[test]
    fn settings_storage_error_never_suggests_changing_the_draft_folder() {
        for language in [Language(true), Language(false)] {
            let detail = |kind| Operation::Folder.error_copy(CommandFailure::Io(kind), language).1;
            let storage = detail(io::ErrorKind::InvalidData);
            assert_eq!(storage, detail(io::ErrorKind::NotADirectory));
            assert!(storage.contains(language.text("draft-folder.bin — обычный файл", "draft-folder.bin is a regular file")));
            let selection = detail(io::ErrorKind::InvalidInput);
            assert!(selection.contains(language.text("Выберите локальную папку", "Choose a local folder")));
            assert!(!selection.contains("draft-folder.bin"));
            assert!(!storage.contains(language.text("Выберите", "Choose")));
        }
    }

    #[test]
    fn command_errors_keep_exact_titles_and_distinct_causes_in_both_languages() {
        use CommandFailure::*;
        use io::ErrorKind::{InvalidData, PermissionDenied, StorageFull};
        for (operation, ru, en) in [
            (Operation::Folder, "Не удалось сохранить настройки", "Couldn’t save settings"),
            (Operation::Open, "Не удалось открыть черновик", "Couldn’t open the draft"),
            (Operation::Clear, "Не удалось удалить черновики", "Couldn’t delete drafts"),
        ] {
            for (language, title) in [(Language(true), ru), (Language(false), en)] {
                let (actual, detail) = operation.error_copy(Io(PermissionDenied), language);
                assert_eq!(actual, title);
                assert_eq!(detail, language.text("Доступ запрещён. Проверьте разрешения и повторите.", "Access was denied. Check permissions and try again."));
            }
        }
        for (operation, failure, ru, en) in [
            (Operation::Clear, Changed, "Список черновиков изменился.", "The draft list changed."),
            (Operation::Clear, Partial(PermissionDenied), "Очистка выполнена частично: доступ запрещён.", "Cleanup was incomplete: access was denied."),
            (Operation::Clear, Partial(io::ErrorKind::ResourceBusy), "Очистка выполнена частично: файл занят.", "Cleanup was incomplete: a file is in use."),
            (Operation::Clear, Partial(io::ErrorKind::NotFound), "Очистка выполнена частично: файл не найден.", "Cleanup was incomplete: a file wasn’t found."),
            (Operation::Clear, Partial(StorageFull), "Очистка выполнена частично: на диске нет места.", "Cleanup was incomplete: the drive is full."),
            (Operation::Clear, Partial(io::ErrorKind::Other), "Не все файлы удалось удалить.", "Some files couldn’t be deleted."),
            (Operation::Open, Io(InvalidData), "Не удалось подтвердить подлинность черновика.", "The draft couldn’t be verified."),
            (Operation::Open, Viewer, "Windows не удалось открыть файл.", "Windows couldn’t open the file."),
            (Operation::Folder, Io(StorageFull), "На диске нет свободного места.", "The drive is full."),
        ] {
            for (language, cause) in [(Language(true), ru), (Language(false), en)] {
                let detail = operation.error_copy(failure, language).1;
                let action = detail.strip_prefix(cause).expect("wrong cause or language");
                assert!(!action.trim().is_empty());
            }
        }
    }

    #[test]
    fn confirmation_render_rows_keep_path_first_and_full_count_label_in_both_languages() {
        let folder = PathBuf::from(r"C:\Neutral\Черновики");
        let paths = [folder.join("first.bmp"), folder.join("second.bmp")];
        for (language, expected) in [
            (Language(true), [r"Папка: C:\Neutral\Черновики", "Количество черновиков: 2"]),
            (Language(false), [r"Folder: C:\Neutral\Черновики", "Draft count: 2"]),
        ] {
            let [path_row, count_row] = confirmation_rows(language, &folder, &paths);
            assert_eq!(path_row, expected[0], "first row must contain the full folder path");
            assert_eq!(count_row, expected[1], "second row must contain the full label and snapshot count");
        }
    }

    #[test]
    fn trash_hint_does_not_return_after_either_confirmation_answer() {
        let path = PathBuf::from("selected");
        let draft = path.join("only.png");
        let folder = DraftFolder::Available(path.clone(), vec![DraftTile {
            path: draft.clone(),
            image: std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, vec![])),
        }]);
        for delete in [false, true] {
            let mut hovered = true;
            let mut pending = begin_confirmation(&folder, &mut hovered);
            assert!(pending.is_some() && !hovered);
            let command = resolve_confirmation(&mut pending, delete);
            assert!(pending.is_none() && !hovered);
            if delete {
                assert!(matches!(command, Some(SettingsCommand::Clear(p, files)) if p == path && files == [draft.clone()]));
            } else {
                assert!(command.is_none());
            }
        }
    }

    #[test]
    fn cancel_consumes_without_dispatch_and_delete_requires_a_fresh_snapshot() {
        let folder = PathBuf::from("selected");
        let paths = vec![folder.join("2.png"), folder.join("1.bmp")];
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
        let tiles = ["first.bmp", "other.png"].map(|name| DraftTile {
            path: p.join(name),
            image: std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Bmp, vec![])),
        });
        let folder = DraftFolder::Available(p.clone(), tiles.into());
        assert_eq!(folder.count(), Some(2));
        let second = p.join("other.png");
        assert!(matches!(folder.open_tile(0, None), Some(SettingsCommand::Open(path)) if path == p.join("first.bmp")));
        for expected in [Some(second.as_path()), None] {
            assert!(matches!(folder.open_tile(1, expected), Some(SettingsCommand::Open(selected)) if selected == second && selected.is_absolute()));
        }
        assert!(folder.open_tile(1, Some(&p.join("first.bmp"))).is_none());
        assert_eq!(
            folder.snapshot(),
            Some((p.clone(), vec![p.join("first.bmp"), p.join("other.png")]))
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
