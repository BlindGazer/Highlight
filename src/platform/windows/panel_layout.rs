//! Convert logical toolbar dimensions to physical pixels and fit them to the screen.

pub(crate) fn scale(value: i32, dpi: u32) -> i32 {
    (value * dpi as i32 + 48) / 96
}

pub(crate) const CARD_VERTICAL_GAP: i32 = 6;
pub(crate) const CARD_VERTICAL_MARGIN: i32 = 1;
pub(crate) const CARD_HORIZONTAL_MARGIN: i32 = 4;
pub(crate) const CARD_SIDE_GAP: i32 = 8;
const SIDE_ROW_LEFT: i32 = 12;

/// Use the ordinary upper row if the full palette fits below it. Otherwise
/// leave room for a side palette or its scroll viewport.
pub(crate) fn toolbar_origin(work: windows_sys::Win32::Foundation::RECT, dpi: u32,
    row: (i32, i32), palette: (i32, i32),
) -> (i32, i32) {
    let (width, height) = (work.right - work.left, work.bottom - work.top);
    let (row_width, row_height) = row;
    let (palette_width, palette_height) = palette;
    let center = work.left + ((width - row_width) / 2).max(0);
    let normal_top = scale(6, dpi);
    let below = height - normal_top - row_height - scale(CARD_VERTICAL_GAP, dpi)
        - scale(CARD_VERTICAL_MARGIN, dpi);
    if palette_height <= below {
        (center, work.top + normal_top)
    } else if scale(SIDE_ROW_LEFT, dpi) + row_width + scale(CARD_SIDE_GAP, dpi)
        + palette_width + scale(CARD_HORIZONTAL_MARGIN, dpi) <= width
        && palette_height + 2 * scale(CARD_VERTICAL_MARGIN, dpi) <= height
    {
        // A side palette can coexist with the shorter dimming card below
        // the ordinary top row. Centering the row would strand that card.
        let top = if scale(crate::ui::toolbar_options::DIMMING_HEIGHT, dpi) <= below {
            normal_top
        } else {
            ((height - row_height) / 2).max(0)
        };
        (work.left + scale(SIDE_ROW_LEFT, dpi), work.top + top)
    } else {
        (center, work.top + scale(1, dpi))
    }
}

#[cfg(test)]
mod tests {
    use super::{scale, toolbar_origin};
    use windows_sys::Win32::Foundation::RECT;

    #[test]
    fn shallow_toolbar_reserves_room_for_palette() {
        let work = |width, height| RECT { left: -50, top: 20, right: width - 50, bottom: height + 20 };
        let at_height = |height| toolbar_origin(work(1431, height), 216, (864, 104), (455, 200));
        assert_eq!(at_height(340), (233, 34));
        assert_eq!(at_height(334), (233, 34));
        assert_eq!(at_height(333), (-23, 34));
        assert_eq!(at_height(328), (-23, 34));
        assert_eq!(at_height(327), (-23, 131));
        assert_eq!(at_height(325), (-23, 130));
        assert_eq!(at_height(220), (-23, 78));
        assert_eq!(at_height(205), (-23, 70));
        assert_eq!(at_height(204), (-23, 70));
        assert_eq!(at_height(203), (233, 22));
        assert_eq!(toolbar_origin(work(1373, 204), 216, (864, 104), (455, 200)), (-23, 70));
        assert_eq!(toolbar_origin(work(1372, 204), 216, (864, 104), (455, 200)), (204, 22));
        assert_eq!(toolbar_origin(work(800, 220), 216, (783, 95), (455, 200)), (-42, 22));
    }
    #[test]
    fn fits_gpui_toolbar_at_normal_and_high_dpi() {
        use crate::ui::{toolbar::Button::Pen, toolbar_layout::ToolbarLayout};
        // At 300% the 267-DIP row misses by one pixel. Keep the real DPI and overflow.
        for (available, dpi, expected) in [(800, 144, (576, 69)), (800, 288, (693, 126)), (801, 288, (801, 126))] {
            let row = ToolbarLayout::for_width(available, dpi, Pen).unwrap();
            assert_eq!((scale(row.width(), dpi), scale(row.height(), dpi)), expected);
        }
    }
}
