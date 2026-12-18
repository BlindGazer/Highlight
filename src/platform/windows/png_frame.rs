//! Lossless, opaque export of a top-down GDI frame. File ownership and
//! replacement are deliberately left to the camera and draft workflows.
use std::io::{self, Write};

pub(super) fn encode(
    output: &mut impl Write,
    width: u32,
    height: u32,
    pixels: &[u32],
) -> io::Result<()> {
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) != pixels.len() as u64 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Размер буфера не совпадает с кадром"));
    }
    let mut encoder = png::Encoder::new(output, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header()?;
    let mut stream = writer.stream_writer()?;
    let mut rgb = vec![0; width as usize * 3];
    for row in pixels.chunks_exact(width as usize) {
        for (out, pixel) in rgb.chunks_exact_mut(3).zip(row) {
            // The high byte of BGRX is padding, not opacity.
            out.copy_from_slice(&pixel.to_be_bytes()[1..]);
        }
        stream.write_all(&rgb)?;
    }
    // Drop alone can discard the error writing the last chunk.
    stream.finish()?;
    writer.finish()?;
    Ok(())
}

#[cfg(test)]
pub(super) fn sample() -> super::paint::Frame {
    // HI, two one-pixel lines, a solid field and asymmetric corner colours.
    let mut pixels = vec![0xffe8f1fc; 160 * 90];
    for y in 10..29 {
        for x in 15..36 {
            if x == 15 || x == 23 || (x < 23 && y == 19)
                || x == 31 || (x >= 27 && (y == 10 || y == 28))
            {
                pixels[y * 160 + x] = 0x102234;
            }
        }
    }
    for x in 0..160 {
        pixels[(42 + x / 5) * 160 + x] = 0xe22473;
        pixels[80 * 160 + x] = 0x124cdd;
    }
    pixels[0] = 0xfecb00;
    pixels[160 * 90 - 1] = 0x17c50b;
    super::paint::Frame { width: 160, height: 90, pixels }
}

#[cfg(test)]
pub(super) fn assert_frame(bytes: &[u8], width: u32, height: u32, pixels: &[u32]) {
    let decoded = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).unwrap().to_rgba8();
    assert_eq!(decoded.dimensions(), (width, height));
    assert_eq!(decoded.len(), pixels.len() * 4);
    for (pixel, &expected) in decoded.pixels().zip(pixels) {
        assert_eq!(pixel.0, [(expected >> 16) as u8, (expected >> 8) as u8, expected as u8, 255]);
    }
}

#[test]
fn refuses_a_short_write_even_in_the_final_chunk() {
    let frame = sample();
    let mut complete = Vec::new();
    encode(&mut complete, frame.width, frame.height, &frame.pixels).unwrap();
    for limit in [0, 33, complete.len() / 2, complete.len() - 1] {
        let mut short = vec![0; limit];
        assert!(encode(&mut short.as_mut_slice(), frame.width, frame.height, &frame.pixels).is_err());
    }
}
