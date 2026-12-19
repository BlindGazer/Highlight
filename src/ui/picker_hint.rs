//! Instruction card shown while the document eyedropper is armed.
use gpui::{Context, FontWeight, Render, Window, WindowAppearance, div, prelude::*, px, rgb};

use super::settings::Language;

pub(crate) struct PickerHint(pub(crate) Language);

impl Render for PickerHint {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
        let [surface, ink, edge, muted] = if dark {
            [0x2b2b2b, 0xf5f5f5, 0x494949, 0xbababa]
        } else {
            [0xffffff, 0x1b1b1b, 0xdbdbdb, 0x515151]
        }.map(rgb);
        let (surface, ink, edge, muted) = cx.try_global::<super::contrast::Contrast>()
            .map_or((surface, ink, edge, muted), |c| (rgb(c.surface), rgb(c.text), rgb(c.text), rgb(c.text)));
        div().size_full().flex().flex_col().gap(px(3.)).p(px(10.)).border_1()
            .border_color(edge).rounded(px(8.)).bg(surface).text_color(ink).font_family("Segoe UI")
            .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD)
                .child(self.0.text("Выберите точку на документе", "Select a point on the document")))
            .child(div().text_size(px(12.)).text_color(muted).child(self.0.text(
                "Щелчок — взять исходный цвет. Esc — отменить выбор.",
                "Click to sample the original color. Press Esc to cancel.",
            )))
    }
}
