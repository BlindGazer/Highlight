//! Windows high-contrast colors for GPUI surfaces.
use windows_sys::{
    Win32::{
        Graphics::Gdi::*,
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SystemParametersInfoW},
        },
    },
};
fn rgb_from_colorref(value: u32) -> u32 {
    ((value & 0xff) << 16) | (value & 0xff00) | ((value >> 16) & 0xff)
}

pub(super) fn contrast() -> Option<crate::ui::contrast::Contrast> {
    let mut data = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    // SAFETY: The system writes one initialized HIGHCONTRASTW structure.
    unsafe {
        if SystemParametersInfoW(SPI_GETHIGHCONTRAST, data.cbSize, (&mut data as *mut HIGHCONTRASTW).cast(), 0) == 0
            || data.dwFlags & HCF_HIGHCONTRASTON == 0
        {
            return None;
        }
        Some(crate::ui::contrast::Contrast {
            surface: rgb_from_colorref(GetSysColor(COLOR_WINDOW)),
            text: rgb_from_colorref(GetSysColor(COLOR_WINDOWTEXT)),
            selection: rgb_from_colorref(GetSysColor(COLOR_HIGHLIGHT)),
            selection_text: rgb_from_colorref(GetSysColor(COLOR_HIGHLIGHTTEXT)),
            disabled: rgb_from_colorref(GetSysColor(COLOR_GRAYTEXT)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn converts_colorref_to_gpui_rgb_without_swapping_green() {
        assert_eq!(rgb_from_colorref(0x003456ab), 0xab5634);
    }

}
