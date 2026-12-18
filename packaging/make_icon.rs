//! cargo run --locked --example make_icon -- --write
//! Omit --write to check the assets against the approved SVG without changing them.
use image::{
    ExtendedColorType,
    codecs::ico::{IcoEncoder, IcoFrame},
};
use resvg::{tiny_skia, usvg};
use std::{error::Error, fs, path::Path};

fn main() -> Result<(), Box<dyn Error>> {
    let write = match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [] => false,
        [flag] if flag == "--write" => true,
        _ => return Err("usage: make_icon [--write]".into()),
    };
    let svg = include_bytes!("../docs/design/app-icon/highlight-icon.svg");
    let tree = usvg::Tree::from_data(svg, &usvg::Options::default())?;
    let mut frames = Vec::new();
    let mut wizard = Vec::new();
    for side in [16, 20, 24, 28, 32, 36, 40, 48, 64, 96, 128, 256] {
        let mut pixmap = tiny_skia::Pixmap::new(side, side).ok_or("invalid icon size")?;
        let scale = side as f32 / tree.size().width();
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        let png = pixmap.encode_png()?;
        if side == 32 {
            wizard = png.clone();
        }
        frames.push(IcoFrame::with_encoded(
            png,
            side,
            side,
            ExtendedColorType::Rgba8,
        )?);
    }
    let mut ico = Vec::new();
    IcoEncoder::new(&mut ico).encode_images(&frames)?;
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("packaging/assets");
    for (name, data) in [("Highlight.ico", ico), ("Highlight.png", wizard)] {
        let path = assets.join(name);
        if write {
            fs::write(path, data)?;
        } else if fs::read(path)? != data {
            return Err(format!("{name} differs from the rendered SVG").into());
        }
    }
    Ok(())
}
