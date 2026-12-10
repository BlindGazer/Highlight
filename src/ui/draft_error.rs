use std::io;

use gpui::{Context, FontWeight, Render, Window, WindowAppearance, div, prelude::*, px, rgb};

use super::settings::Language;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Cause { Capture, Access, DiskFull, Other }

impl Cause {
    pub(crate) fn classify(capture_failed: bool, error: &io::Error) -> Self {
        if capture_failed { return Self::Capture; }
        match (error.kind(), error.raw_os_error()) {
            (io::ErrorKind::StorageFull, _) | (_, Some(39 | 112)) => Self::DiskFull,
            (io::ErrorKind::PermissionDenied, _) => Self::Access,
            _ => Self::Other,
        }
    }

    fn detail(self, language: Language) -> &'static str {
        let t = |ru, en| language.text(ru, en);
        match self {
            Cause::Access => t("Нет доступа к папке. Проверьте разрешения и повторите сохранение. Разметка не потеряна.", "The folder can’t be accessed. Check permissions and try saving again. Your markup is still here."),
            Cause::DiskFull => t("На диске нет свободного места. Освободите место и повторите сохранение. Разметка не потеряна.", "The drive is out of space. Free up space and try saving again. Your markup is still here."),
            Cause::Capture => t("Не удалось получить изображение экрана. Повторите сохранение. Разметка не потеряна.", "The screen image couldn’t be captured. Try saving again. Your markup is still here."),
            Cause::Other => t("Не удалось записать черновик. Проверьте, что папки черновиков и настроек доступны для записи, затем повторите сохранение. Разметка не потеряна.", "The draft couldn’t be written. Check that the draft and settings folders are writable, then try saving again. Your markup is still here."),
        }
    }
}

pub(crate) struct DraftError(pub(crate) Language, pub(crate) Cause);

impl Render for DraftError {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = |ru, en| self.0.text(ru, en);
        let detail = self.1.detail(self.0);
        let dark = matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
        let [card, ink, muted, edge] = if dark { [0x2b2b2b, 0xf5f5f5, 0xbababa, 0x494949] } else { [0xffffff, 0x1b1b1b, 0x515151, 0xdbdbdb] }.map(rgb);
        let (card, ink, muted, edge) = cx.try_global::<super::contrast::Contrast>()
            .map_or((card, ink, muted, edge), |c| (rgb(c.surface), rgb(c.text), rgb(c.text), rgb(c.text)));
        div().size_full().flex().flex_col().gap(px(4.)).p(px(10.)).rounded(px(8.))
            .border_1().border_color(edge).bg(card).text_color(ink).font_family("Segoe UI")
            .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(t("Не удалось сохранить черновик", "Couldn’t save the draft")))
            .child(div().text_size(px(12.)).text_color(muted).child(detail))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn access_message_matches_the_approved_dictionary_in_both_languages() {
        let dictionary = include_str!("../../docs/design/3.4-r3/copy.md");
        let approved_row = format!(
            "| {} | {} |",
            Cause::Access.detail(Language(true)),
            Cause::Access.detail(Language(false)),
        );
        assert!(dictionary.lines().any(|line| line == approved_row.as_str()));
    }

    #[test]
    fn capture_failure_never_claims_folder_permissions_or_disk_space() {
        assert_eq!(Cause::classify(true, &io::Error::from_raw_os_error(5)), Cause::Capture);
        assert_eq!(Cause::classify(false, &io::Error::from_raw_os_error(5)), Cause::Access);
        assert_eq!(Cause::classify(false, &io::Error::from_raw_os_error(112)), Cause::DiskFull);
        assert_eq!(Cause::classify(false, &io::Error::other("unknown")), Cause::Other);
    }
}
