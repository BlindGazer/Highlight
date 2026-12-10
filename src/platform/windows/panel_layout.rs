//! Toolbar coordinates in logical pixels. Scale edges, not accumulated widths.
pub(crate) const WIDTH: i32 = 444;
pub(crate) const HEIGHT: i32 = 44;
pub(crate) const INK_BUTTON: i32 = 36;
pub(crate) const INK_GROUP_WIDTH: i32 = 80;
const INK_GROUP_LEFT: i32 = 162;
const INK_GROUP_TOP: i32 = 4;
const LEFT: [i32; 11] = [6, 44, 82, 120, 164, 208, 246, 284, 328, 366, 406];

pub(crate) fn scale(value: i32, dpi: u32) -> i32 {
    (value * dpi as i32 + 48) / 96
}

pub(crate) fn fit(dpi: u32, width: i32) -> u32 {
    dpi.min((width.max(1) as u32 * 96) / WIDTH as u32).max(1)
}
pub(crate) fn tip_y(panel_bottom: i32, panel_top: i32, top: i32, bottom: i32, height: i32) -> i32 {
    if panel_bottom + 4 + height <= bottom {
        panel_bottom + 4
    } else {
        (panel_top - 4 - height).max(top)
    }
}

pub(crate) fn command(index: usize, dpi: u32) -> (i32, i32, i32, i32) {
    let left = LEFT[index];
    (
        scale(left, dpi),
        scale(6, dpi),
        scale(left + 32, dpi) - scale(left, dpi),
        scale(38, dpi) - scale(6, dpi),
    )
}

/// Bounding rectangle of both GPUI controls, relative to the native panel.
pub(crate) fn ink_group(dpi: u32) -> (i32, i32, i32, i32) {
    let x = scale(INK_GROUP_LEFT, dpi);
    let y = scale(INK_GROUP_TOP, dpi);
    (
        x,
        y,
        scale(INK_GROUP_LEFT + INK_GROUP_WIDTH, dpi) - x,
        scale(INK_GROUP_TOP + INK_BUTTON, dpi) - y,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn narrow_screen_and_expanded_tooltip() {
        let dpi = fit(288, 1024);
        let (x, _, w, _) = command(10, dpi);
        assert!(x + w <= 1024 && scale(WIDTH, dpi) <= 1024);
        assert!(tip_y(100, 20, 0, 1080, 32) >= 100);
        assert!(tip_y(1040, 960, 0, 1080, 64) + 64 <= 960);
    }
    #[test]
    fn ink_group_stays_between_native_neighbors() {
        for dpi in [96, 120, 144, 192, 216, 288] {
            let (left, top, width, height) = ink_group(dpi);
            let (before, _, before_width, _) = command(3, dpi);
            let (after, _, _, _) = command(6, dpi);
            assert!(before + before_width < left);
            assert!(left + width < after);
            assert!(top > 0 && top + height < scale(HEIGHT, dpi));
        }
        assert_eq!(ink_group(96), (162, 4, 80, 36));
    }

    #[test]
    fn grouped_commands_fit_one_row_at_each_scale() {
        for dpi in [96, 120, 144, 192, 216, 288] {
            let mut right = 0;
            for n in 0..LEFT.len() {
                let (x, y, w, h) = command(n, dpi);
                assert!(x > right && w > 0 && h > 0);
                assert_eq!(y, scale(6, dpi));
                assert!(y + h < scale(HEIGHT, dpi));
                right = x + w;
            }
            assert!(right < scale(WIDTH, dpi));
        }
    }
}
