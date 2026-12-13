//! Capture visible GPUI control geometry without adding a hit target.
use std::sync::{Arc, Mutex};

use gpui::{Bounds, IntoElement, Pixels, Styled, Window, canvas};

/// Visible client-relative physical edges, tied to the metrics of the painted frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AutomationRect {
    pub(crate) edges: [f64; 4],
    pub(crate) client_size: [f64; 2],
    pub(crate) dpi: f64,
}

pub(crate) type AutomationBounds = Arc<Mutex<Option<AutomationRect>>>;
pub(crate) type AutomationClientSize = fn(&Window) -> Option<[f64; 2]>;

pub(crate) fn automation_geometry(
    target: AutomationBounds,
    border: Pixels,
    client_size: AutomationClientSize,
) -> impl IntoElement {
    automation_geometry_with_border(target, [border; 4], client_size)
}

pub(crate) fn automation_geometry_with_border(
    target: AutomationBounds,
    [top, right, bottom, left]: [Pixels; 4],
    client_size: AutomationClientSize,
) -> impl IntoElement {
    // The absolute child starts at the padding box; include the actual border.
    canvas(|_, _, _| (), move |bounds: Bounds<Pixels>, (), window, _| {
        let clip = window.content_mask().bounds;
        let left = bounds.left().max(clip.left());
        let top = bounds.top().max(clip.top());
        let right = bounds.right().min(clip.right());
        let bottom = bounds.bottom().min(clip.bottom());
        let scale = f64::from(window.scale_factor());
        let size = client_size(window);
        let physical = |edge| f64::from(f32::from(edge)) * scale;
        if let Ok(mut visible) = target.lock() {
            *visible = size.filter(|_| left < right && top < bottom).map(|client_size| AutomationRect {
                edges: [left, top, right, bottom].map(physical),
                client_size,
                dpi: scale * 96.,
            });
        }
    })
    .absolute()
    .top(-top)
    .left(-left)
    .right(-right)
    .bottom(-bottom)
}
