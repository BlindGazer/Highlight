use gpui::{Context, FocusHandle, FontWeight, Render, Window, WindowAppearance, div, prelude::*, px, rgb};

use super::settings::Language;

#[derive(Clone, Copy)]
pub(crate) enum Notice {
    Startup,
    ShortcutInUse,
    ShortcutUnavailable,
    SettingsRead,
    SettingsOpen,
    TrayRestore,
    TrayOpen,
    InkMenuOpen,
    InkControlsOpen,
    PickColor,
    EyedropperStart,
    RgbDialog,
    MarkupOpen,
    DimmingUnavailable,
    DimmingSave,
    CaptureUnavailable,
}

impl Notice {
    pub(crate) fn copy(self, language: Language) -> (&'static str, &'static str) {
        let t = |ru, en| language.text(ru, en);
        match self {
            Self::Startup => (t("Не удалось запустить Highlight", "Couldn’t start Highlight"), t("Перезапустите приложение. Если ошибка повторится, обратитесь в поддержку.", "Restart the app. If the problem persists, contact support.")),
            Self::ShortcutInUse => (t("Сочетание клавиш занято", "Keyboard shortcut in use"), t("Другое приложение или Windows уже использует Ctrl+Win+Z. Освободите сочетание и перезапустите Highlight.", "Another app or Windows is already using Ctrl+Win+Z. Free up the shortcut and restart Highlight.")),
            Self::ShortcutUnavailable => (t("Не удалось включить сочетание клавиш", "Couldn’t enable the keyboard shortcut"), t("Перезапустите Highlight, чтобы повторить регистрацию Ctrl+Win+Z.", "Restart Highlight to try registering Ctrl+Win+Z again.")),
            Self::SettingsOpen => (t("Не удалось открыть настройки", "Couldn’t open Settings"), t("Повторите команду из меню трея.", "Try the command again from the tray menu.")),
            Self::TrayOpen => (t("Не удалось открыть меню Highlight", "Couldn’t open the Highlight menu"), t("Повторите попытку через значок Highlight. Если ошибка повторится, перезапустите приложение.", "Try opening the menu from the Highlight icon again. If the problem persists, restart the app.")),
            Self::TrayRestore => (t("Не удалось восстановить значок", "Couldn’t restore the tray icon"), t("Перезапустите Highlight.", "Restart Highlight.")),
            Self::InkControlsOpen => (t("Не удалось показать команды разметки", "Couldn’t show the markup controls"), t("Нажмите Ctrl+Win+Z, чтобы снова открыть разметку.", "Press Ctrl+Win+Z to open markup again.")),
            Self::InkMenuOpen => (t("Не удалось открыть меню разметки", "Couldn’t open the markup menu"), t("Повторите попытку с панели разметки.", "Try again from the markup toolbar.")),
            Self::EyedropperStart => (t("Не удалось включить пипетку", "Couldn’t start the eyedropper"), t("Попробуйте снова открыть пипетку из палитры.", "Try opening the eyedropper from the palette again.")),
            Self::PickColor => (t("Не удалось выбрать цвет документа", "Couldn’t sample the document color"), t("Снова включите пипетку и выберите точку на документе.", "Turn on the eyedropper and select a point on the document again.")),
            Self::RgbDialog => (t("Не удалось открыть выбор RGB", "Couldn’t open the RGB picker"), t("Попробуйте снова выбрать RGB. Текущий цвет не изменён.", "Try opening the RGB picker again. The current color is unchanged.")),
            Self::MarkupOpen => (t("Не удалось открыть разметку", "Couldn’t open markup"), t("Не удалось подготовить или показать слои разметки. Нажмите Ctrl+Win+Z, чтобы повторить попытку.", "The markup layers couldn’t be prepared or shown. Press Ctrl+Win+Z to try again.")),
            Self::DimmingUnavailable => (t("Не удалось изменить затемнение", "Couldn’t change dimming"), t("Повторите попытку с панели разметки.", "Try again from the markup toolbar.")),
            Self::DimmingSave => (t("Не удалось сохранить настройки", "Couldn’t save settings"), t("Уровень затемнения не записан. Проверьте доступ и свободное место в папке настроек, затем повторите попытку.", "The dimming level wasn’t saved. Check permissions and free space in the settings folder, then try again.")),
            Self::CaptureUnavailable => (t("Не удалось открыть «Ножницы»", "Couldn’t open Snipping Tool"), t("Попробуйте вызвать «Ножницы» сочетанием Win+Shift+S.", "Try opening Snipping Tool with Win+Shift+S.")),
            Self::SettingsRead => (t("Не удалось прочитать настройки", "Couldn’t read the settings"), t("Использованы настройки по умолчанию.", "Default settings are in use.")),
        }
    }
}

pub(crate) struct StartupNotice {
    notice: Notice,
    language: Language,
    focus: FocusHandle,
    cancel_focus: FocusHandle,
    fatal: bool,
    diagnostic: Option<String>,
    capture_result: Option<Box<dyn Fn(bool)>>,
}

impl StartupNotice {
    pub(crate) fn new(notice: Notice, language: Language, fatal: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus);
        Self { notice, language, focus, cancel_focus: cx.focus_handle(), fatal, diagnostic: None, capture_result: None }
    }

    pub(crate) fn on_capture_result(&mut self, callback: impl Fn(bool) + 'static) {
        self.capture_result = Some(Box::new(callback));
    }

    fn dismiss(&mut self, cancel: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(done) = self.capture_result.take() {
            done(cancel);
        }
        if self.fatal { cx.quit(); } else { window.remove_window(); }
    }

    pub(crate) fn set_diagnostic(&mut self, diagnostic: String) {
        self.diagnostic = Some(diagnostic);
    }
}

impl Render for StartupNotice {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let capture = self.capture_result.is_some();
        let accept = self.language.text("Вернуться к рисунку", "Return to markup");
        let close_markup = self.language.text("Закрыть разметку", "Close markup");
        let close = self.language.text("Закрыть", "Close");
        let (title, detail) = self.notice.copy(self.language);
        let dark = matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
        let (surface, text) = cx.try_global::<super::contrast::Contrast>().map_or_else(
            || if dark { (rgb(0x2b2b2b), rgb(0xf5f5f5)) } else { (rgb(0xffffff), rgb(0x1b1b1b)) },
            |c| (rgb(c.surface), rgb(c.text)),
        );
        div().id("startup-notice").size_full().flex().flex_col()
            .gap(px(12.)).p(px(16.)).bg(surface).text_color(text).font_family("Segoe UI")
            .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child(title))
            .child(div().text_size(px(14.)).child(detail))
            .children(self.diagnostic.clone().map(|detail| div().text_size(px(12.)).child(detail)))
            .child(div().flex().gap(px(8.)).child(div().id("close-startup-notice").track_focus(&self.focus).px(px(12.)).py(px(5.)).border_1()
                .border_color(text).focus(move |style| style.border_dashed()).rounded(px(4.)).child(if capture { accept } else { close })
                .on_click(cx.listener(|v, _, window, cx| v.dismiss(false, window, cx))))
                .when(capture, |row| row.child(div().id("close-markup").track_focus(&self.cancel_focus).px(px(12.)).py(px(5.)).border_1()
                    .border_color(text).focus(move |style| style.border_dashed()).rounded(px(4.)).child(close_markup)
                    .on_click(cx.listener(|v, _, window, cx| v.dismiss(true, window, cx))))))
            .on_key_down(cx.listener(|v, event: &gpui::KeyDownEvent, window, cx| {
                let mods = event.keystroke.modifiers;
                if mods.alt || mods.control || mods.platform || event.is_held { return; }
                match event.keystroke.key.as_str() {
                    "tab" if v.capture_result.is_some() => {
                        let next = if v.cancel_focus.is_focused(window) { &v.focus } else { &v.cancel_focus };
                        window.focus(next);
                        cx.notify();
                    }
                    "escape" => v.dismiss(true, window, cx),
                    "enter" | "space" if !mods.shift => {
                        v.dismiss(v.cancel_focus.is_focused(window), window, cx);
                    }
                    _ => return,
                }
                window.prevent_default();
                cx.stop_propagation();
            }))
    }
}
