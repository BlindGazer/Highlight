pub(crate) mod automation_geometry;
pub(crate) mod contrast;
pub(crate) mod draft_error;
pub(crate) mod ink_menu;
pub(crate) mod picker_hint;
pub(crate) mod startup_notice;
pub(crate) mod menu_motion;
pub(crate) mod settings;
pub(crate) mod tray_menu;
pub(crate) mod toolbar;
pub(crate) mod toolbar_layout;
pub(crate) mod toolbar_options;
pub(crate) mod canvas;

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

pub(crate) struct Icons;

macro_rules! fluent {
    ($name:literal) => { (concat!("ic_fluent_", $name, "_24_regular.svg"), include_bytes!(concat!("../../docs/design/icons/ic_fluent_", $name, "_24_regular.svg"))) };
}
const ICONS: &[(&str, &[u8])] = &[
    (
        "toolbar-more.svg",
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="5" cy="12" r="1.6"/><circle cx="12" cy="12" r="1.6"/><circle cx="19" cy="12" r="1.6"/></svg>"#,
    ),
    fluent!("pen"), fluent!("highlight"), fluent!("rectangle_landscape"), fluent!("circle"),
    fluent!("line_thickness"), fluent!("brightness_high"), fluent!("camera"),
    (
        "dim-slash.svg",
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect y="11" width="24" height="2" rx="1" transform="rotate(45 12 12)"/></svg>"#,
    ),
    (
        "fill-hatch.svg",
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="15" height="11" viewBox="0 0 15 11"><path d="M-11 11 0 0 M-5.343 11 5.657 0 M0.314 11 11.314 0 M5.971 11 16.971 0 M11.628 11 22.628 0" stroke="black" fill="none"/></svg>"#,
    ),
    (
        "shape-style.svg",
        include_bytes!("../../docs/design/icons/ic_fluent_paint_bucket_24_regular.svg"),
    ),
    (
        "color.svg",
        include_bytes!("../../docs/design/icons/ic_fluent_color_24_regular.svg"),
    ),
    (
        "eyedropper.svg",
        include_bytes!("../../docs/design/icons/ic_fluent_eyedropper_24_regular.svg"),
    ),
    (
        "settings.svg",
        include_bytes!("../../docs/design/icons/ic_fluent_settings_24_regular.svg"),
    ),
    (
        "exit.svg",
        include_bytes!("../../docs/design/icons/ic_fluent_sign_out_24_regular.svg"),
    ),
    (
        "folder.svg",
        include_bytes!("../../docs/design/icons/ic_fluent_folder_24_regular.svg"),
    ),
    (
        "delete.svg",
        include_bytes!("../../docs/design/icons/ic_fluent_delete_24_regular.svg"),
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fluent_icons_resolve_on_a_24_unit_canvas() {
        let aliases = ["shape-style.svg", "color.svg", "eyedropper.svg", "settings.svg", "exit.svg", "folder.svg", "delete.svg", "ic_fluent_pen_24_regular.svg", "ic_fluent_highlight_24_regular.svg", "ic_fluent_rectangle_landscape_24_regular.svg", "ic_fluent_circle_24_regular.svg", "ic_fluent_line_thickness_24_regular.svg", "ic_fluent_brightness_high_24_regular.svg", "ic_fluent_camera_24_regular.svg"];
        for alias in aliases {
            let bytes = Icons.load(alias).unwrap().expect("missing Fluent SVG");
            let svg = std::str::from_utf8(bytes.as_ref()).unwrap();
            assert!(svg.contains("viewBox=\"0 0 24 24\""), "unexpected canvas: {alias}");
            assert!(svg.contains("<path"), "missing outline: {alias}");
            assert_eq!(Icons.list(alias).unwrap().len(), 1, "duplicate alias: {alias}");
        }
        assert!(Icons.load("missing.svg").unwrap().is_none());
    }
}

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .find_map(|&(name, bytes)| (name == path).then_some(Cow::Borrowed(bytes))))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|&(name, _)| name.into())
            .collect())
    }
}
