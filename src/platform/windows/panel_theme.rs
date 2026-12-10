//! App-theme colours for the toolbar and its own tooltip; never recolour ink.
use std::ptr::null_mut;
use windows_sys::{
    Win32::{
        Foundation::ERROR_SUCCESS,
        Graphics::Gdi::*,
        System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SystemParametersInfoW},
        },
    },
    core::w,
};
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Palette {
    pub surface: u32,
    pub text: u32,
    pub hover: u32,
    pub accent: u32,
}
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

fn normal(light: bool) -> Palette {
    if light {
        Palette {
            surface: 0xf9f9f9,
            text: 0x202020,
            hover: 0xe6e6e6,
            accent: 0x9e5700,
        }
    } else {
        Palette {
            surface: 0x292929,
            text: 0xf3f3f3,
            hover: 0x424242,
            accent: 0xf2c782,
        }
    }
}
#[cfg(test)]
thread_local! {static TEST_PALETTE:std::cell::Cell<Option<Palette>>=const{std::cell::Cell::new(None)};}
#[cfg(test)]
pub(super) fn test_palette(value: Option<Palette>) {
    TEST_PALETTE.set(value);
}
#[cfg(test)]
pub(super) fn test_light(value: Option<bool>) {
    test_palette(value.map(normal));
}
pub(super) fn current() -> Palette {
    #[cfg(test)]
    if let Some(palette) = TEST_PALETTE.get() {
        return palette;
    }
    unsafe {
        let mut hc = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        if SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            (&mut hc as *mut HIGHCONTRASTW).cast(),
            0,
        ) != 0
            && hc.dwFlags & HCF_HIGHCONTRASTON != 0
        {
            return Palette {
                surface: GetSysColor(COLOR_WINDOW),
                text: GetSysColor(COLOR_WINDOWTEXT),
                hover: GetSysColor(COLOR_BTNFACE),
                accent: GetSysColor(COLOR_HIGHLIGHT),
            };
        }
        let mut data = 1u32;
        let mut len = 4;
        let ok = RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut data as *mut u32).cast(),
            &mut len,
        );
        normal(ok != ERROR_SUCCESS || data != 0)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn converts_colorref_to_gpui_rgb_without_swapping_green() {
        assert_eq!(rgb_from_colorref(0x003456ab), 0xab5634);
    }

    #[test]
    fn light_and_dark_use_distinct_surfaces_and_legible_text() {
        let (l, d) = (normal(true), normal(false));
        assert!(l.surface > l.text && d.text > d.surface);
        assert_ne!(l.surface, d.surface);
    }
}
