//! Semantic Windows contrast colors, in RGB order for GPUI.
#[derive(Clone, Copy)]
pub(crate) struct Contrast {
    pub surface: u32,
    pub text: u32,
    pub selection: u32,
    pub selection_text: u32,
    pub disabled: u32,
}

impl gpui::Global for Contrast {}
