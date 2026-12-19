//! Responsive toolbar geometry and command ordering, independent of window placement.
use super::toolbar::Button::{self, *};

pub(super) const REGULAR_BUTTON: i32 = 36;
const COMPACT_BUTTON: i32 = 32;
const DRAWING_TOOLS: [Button; 4] = [Pen, Marker, Rectangle, Ellipse];
const PARAMETERS: [Button; 2] = [Palette, Width];
pub(super) const FULL_ROW: [Button; 9] = [Pen, Marker, Rectangle, Ellipse, Shape, Palette, Width, Dim, Camera];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowCommand {
    Tool(Button),
    More,
    Divider,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ToolbarLayout {
    pub(crate) row: Vec<RowCommand>,
    pub(crate) overflow: Vec<Button>,
    pub(crate) button_side: i32,
}

impl ToolbarLayout {
    fn fits(&self, available_px: i32, dpi: u32) -> bool {
        // Same nearest-pixel rounding as the native client placement.
        (i64::from(self.width()) * i64::from(dpi.max(96)) + 48) / 96 <= i64::from(available_px)
    }

    pub(crate) fn full_row_for_width(available_px: i32, dpi: u32) -> Option<Self> {
        [REGULAR_BUTTON, COMPACT_BUTTON]
            .into_iter()
            .map(Self::full)
            .find(|layout| layout.fits(available_px, dpi))
    }

    pub(crate) fn for_width(available_px: i32, dpi: u32, selected: Button) -> Option<Self> {
        if let Some(layout) = Self::full_row_for_width(available_px, dpi) {
            return Some(layout);
        }
        let mut visible = DRAWING_TOOLS.to_vec();
        let mut overflow = vec![Shape, Dim];
        let mut camera_visible = true;
        loop {
            let mut row: Vec<_> = visible.iter().copied().map(RowCommand::Tool).collect();
            row.push(RowCommand::Divider);
            row.extend(PARAMETERS.map(RowCommand::Tool));
            row.push(RowCommand::More);
            if camera_visible {
                row.extend([RowCommand::Divider, RowCommand::Tool(Camera)]);
            }
            let layout = Self { row, overflow: overflow.clone(), button_side: COMPACT_BUTTON };
            if layout.fits(available_px, dpi) {
                return Some(layout);
            }
            if camera_visible {
                overflow.push(Camera);
                camera_visible = false;
            } else {
                let remove = visible.iter().rposition(|&tool| tool != selected)?;
                overflow.push(visible.remove(remove));
            }
        }
    }

    pub(crate) fn minimum(selected: Button) -> Self {
        Self::for_width(159, 96, selected).expect("minimum toolbar fits at 159 DIP")
    }

    fn full(button_side: i32) -> Self {
        let mut row = Vec::new();
        for tool in FULL_ROW {
            if matches!(tool, Shape | Camera) {
                row.push(RowCommand::Divider);
            }
            row.push(RowCommand::Tool(tool));
        }
        Self { row, overflow: Vec::new(), button_side }
    }

    pub(crate) fn buttons(&self) -> impl Iterator<Item = Button> + '_ {
        self.row.iter().filter_map(|item| match *item {
            RowCommand::Tool(button) => Some(button),
            RowCommand::More => Some(More),
            RowCommand::Divider => None,
        })
    }

    pub(crate) fn width(&self) -> i32 {
        let dividers = self.row.iter().filter(|&&item| item == RowCommand::Divider).count() as i32;
        let items = self.row.len() as i32;
        10 + (items - 1) * 4 + dividers * 5 + (items - dividers) * self.button_side
    }

    pub(crate) fn height(&self) -> i32 {
        self.button_side + 10
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_approved_physical_width_thresholds_in_both_directions() {
        let cases = [(864, 384, 46, vec![]), (800, 348, 42, vec![]), (783, 348, 42, vec![]),
            (782, 312, 42, vec![Shape, Dim]), (702, 312, 42, vec![Shape, Dim]),
            (701, 267, 42, vec![Shape, Dim, Camera]),
            (500, 195, 42, vec![Shape, Dim, Camera, Rectangle, Marker])];
        for (pixels, width, height, overflow) in cases.iter().chain(cases.iter().rev()) {
            let layout = ToolbarLayout::for_width(*pixels, 216, Ellipse).unwrap();
            assert_eq!((layout.width(), layout.height(), &layout.overflow), (*width, *height, overflow));
            assert!(layout.row.contains(&RowCommand::Tool(Ellipse)));
            assert!(!layout.row.contains(&RowCommand::More) == overflow.is_empty());
            for tool in FULL_ROW {
                assert_eq!(usize::from(layout.row.contains(&RowCommand::Tool(tool))) + usize::from(overflow.contains(&tool)), 1);
            }
        }
    }

    #[test]
    fn full_row_switches_to_compact_without_hiding_commands() {
        for (available, expected) in [(864, (384, 46, 36)), (863, (348, 42, 32)),
            (800, (348, 42, 32)), (783, (348, 42, 32))]
        {
            let layout = ToolbarLayout::full_row_for_width(available, 216).unwrap();
            assert_eq!((layout.width(), layout.height(), layout.button_side), expected);
            assert!(layout.row.iter().filter_map(|command| match command {
                RowCommand::Tool(tool) => Some(*tool),
                _ => None,
            }).eq(FULL_ROW));
        }
        assert!(ToolbarLayout::full_row_for_width(782, 216).is_none());
    }

    #[test]
    fn keeps_selected_drawing_tool_and_refuses_an_unusable_row() {
        for selected in DRAWING_TOOLS {
            let layout = ToolbarLayout::for_width(358, 216, selected).unwrap();
            assert_eq!(layout.width(), 159);
            assert_eq!(layout.row, [RowCommand::Tool(selected), RowCommand::Divider,
                RowCommand::Tool(Palette), RowCommand::Tool(Width), RowCommand::More]);
            assert!(ToolbarLayout::for_width(357, 216, selected).is_none());
        }
    }
}
