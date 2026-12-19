use crate::core::{Bounds, Geometry, Mark, Outline, Point, ShapeContour, ShapeFill};
use std::{f64::consts::PI, io, ops::Range};

/// Render onto a buffer already cleared to transparent black.
/// The DIB uses little-endian u32 pixels, laid out in memory as premultiplied BGRA.
pub(super) fn render_cleared<'a>(
    pixels: &mut [u32],
    width: usize,
    height: usize,
    marks: impl IntoIterator<Item = &'a Mark>,
    scale: f64,
) -> io::Result<()> {
    render_layer(pixels, width, height, marks, false, scale)
}

/// Rebuild a test buffer, discarding pixels left by the previous render.
#[cfg(test)]
pub(super) fn render<'a>(
    pixels: &mut [u32],
    width: usize,
    height: usize,
    marks: impl IntoIterator<Item = &'a Mark>,
) -> io::Result<()> {
    render_layer(pixels, width, height, marks, true, 1.)
}

fn render_layer<'a>(
    pixels: &mut [u32],
    width: usize,
    height: usize,
    marks: impl IntoIterator<Item = &'a Mark>,
    clear: bool,
    scale: f64,
) -> io::Result<()> {
    if width.checked_mul(height) != Some(pixels.len()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Pixel buffer does not match the canvas dimensions",
        ));
    }
    if pixels.is_empty() {
        return Ok(());
    }
    if clear {
        pixels.fill(0);
    }
    let mut marks = marks.into_iter().peekable();
    if marks.peek().is_none() {
        return Ok(());
    }

    let mut mask = Mask::new(width, height, pixels.len())?;
    for mark in marks {
        mask.draw(pixels, mark, scale);
    }
    Ok(())
}

struct Mask {
    width: usize,
    height: usize,
    coverage: Vec<u8>,
    dirty: Vec<Range<usize>>,
    rows: Range<usize>,
}

impl Mask {
    fn new(width: usize, height: usize, pixel_count: usize) -> io::Result<Self> {
        let mut coverage = Vec::new();
        coverage.try_reserve_exact(pixel_count)?;
        coverage.resize(pixel_count, 0);
        let mut dirty = Vec::new();
        dirty.try_reserve_exact(height)?;
        dirty.resize(height, 0..0);
        Ok(Self {
            width,
            height,
            coverage,
            dirty,
            rows: 0..0,
        })
    }

    fn draw(&mut self, pixels: &mut [u32], mark: &Mark, scale: f64) {
        let width = f64::from(mark.style.width.get());
        let rgb = mark.style.rgb;
        match &mark.geometry {
            Geometry::Stroke(points) => {
                let radius = width * scale / 2.;
                match points.as_slice() {
                    [] => (),
                    [point] => self.segment((*point).into(), (*point).into(), radius),
                    points => {
                        for pair in points.windows(2) {
                            self.segment(pair[0].into(), pair[1].into(), radius);
                        }
                    }
                }
                self.composite(pixels, rgb, mark.style.brush.opacity());
            }
            Geometry::Outline { shape, anchor, end } => {
                let Bounds { min, max } = Bounds::between(*anchor, *end);
                let (min, max) = (Coord::from(min), Coord::from(max));
                let radius = width / 2.0;
                let reach = radius + 0.5;
                if span(min.0 - reach, max.0 + reach, self.width).is_empty()
                    || span(min.1 - reach, max.1 + reach, self.height).is_empty()
                {
                    return;
                }
                let has_area = min.0 < max.0 && min.1 < max.1;
                let fill_alpha = match mark.style.shape.fill {
                    ShapeFill::Translucent => 41,
                    ShapeFill::Solid => 255,
                    ShapeFill::None => 0,
                };
                if has_area && fill_alpha != 0 {
                    self.fill_shape(*shape, min, max);
                    self.composite(pixels, rgb, fill_alpha);
                }

                // Union contour capsules before compositing, as with a freehand stroke.
                // A dash over the fill blends normally, without darkening its own joins.
                let mut pattern = DashPattern::new(width);
                let dashed = mark.style.shape.contour == ShapeContour::Dashed;
                let mut edge = |a, b| {
                    if dashed {
                        self.dashed_segment(a, b, radius, &mut pattern);
                    } else {
                        self.segment(a, b, radius);
                    }
                };
                if !has_area {
                    edge(min, max);
                } else {
                    match shape {
                        Outline::Rectangle => {
                            let corners = [min, (max.0, min.1), max, (min.0, max.1), min];
                            for pair in corners.windows(2) {
                                edge(pair[0], pair[1]);
                            }
                        }
                        Outline::Ellipse => ellipse_edges(min, max, edge),
                    }
                }
                self.composite(pixels, rgb, if dashed { 204 } else { 255 });
            }
        }
    }

    fn fill_shape(&mut self, shape: Outline, min: Coord, max: Coord) {
        let (center, (rx, ry)) = ellipse_axes(min, max);
        for y in span(min.1 - 0.5, max.1 + 0.5, self.height) {
            // Four vertical samples, with exact horizontal coverage at each sample.
            let samples = [-0.375, -0.125, 0.125, 0.375].map(|offset| {
                let sample_y = y as f64 + offset;
                if sample_y <= min.1 || sample_y >= max.1 {
                    return None;
                }
                Some(match shape {
                    Outline::Rectangle => (min.0, max.0),
                    Outline::Ellipse => {
                        let dy = (sample_y - center.1) / ry;
                        let half_width = rx * (1.0 - dy * dy).max(0.0).sqrt();
                        (center.0 - half_width, center.0 + half_width)
                    }
                })
            });
            let (mut left, mut right) = (f64::INFINITY, f64::NEG_INFINITY);
            let (mut inner_left, mut inner_right) = (f64::NEG_INFINITY, f64::INFINITY);
            for sample in samples {
                if let Some((a, b)) = sample {
                    left = left.min(a);
                    right = right.max(b);
                    inner_left = inner_left.max(a);
                    inner_right = inner_right.min(b);
                } else {
                    (inner_left, inner_right) = (f64::INFINITY, f64::NEG_INFINITY);
                }
            }
            let columns = span(left - 0.5, right + 0.5, self.width);
            if columns.is_empty() {
                continue;
            }
            merge(&mut self.rows, y..y + 1);
            merge(&mut self.dirty[y], columns.clone());
            let row = &mut self.coverage[y * self.width..][..self.width];
            // Only edge pixels need the four-sample calculation. The common
            // interior of all samples is an uninterrupted fully covered span.
            let interior = span(inner_left + 0.5, inner_right - 0.5, self.width);
            let (start, end) = if interior.is_empty() {
                (columns.start, columns.start)
            } else {
                (interior.start, interior.end)
            };
            row[start..end].fill(255);
            for x in (columns.start..start).chain(end..columns.end) {
                let (a, b) = (x as f64 - 0.5, x as f64 + 0.5);
                let covered: f64 = samples
                    .into_iter()
                    .flatten()
                    .map(|(left, right)| (right.min(b) - left.max(a)).max(0.0))
                    .sum();
                row[x] = (covered * (255.0 / 4.0)).round() as u8;
            }
        }
    }

    fn dashed_segment(&mut self, a: Coord, b: Coord, radius: f64, pattern: &mut DashPattern) {
        let delta = (b.0 - a.0, b.1 - a.1);
        let length = delta.0.hypot(delta.1);
        if length == 0.0 {
            if pattern.phase < pattern.dash {
                self.segment(a, b, radius);
            }
            return;
        }
        let phase = pattern.phase;
        pattern.phase = (phase + length).rem_euclid(pattern.period);
        let unit = (delta.0 / length, delta.1 / length);
        let reach = radius + 0.5;
        let mut visible = 0.0..length;
        // Clip the centerline against the canvas expanded by the round caps.
        // Skip the off-screen dash cycles without resetting phase at the clip edge.
        if !clip_axis(
            &mut visible,
            a.0,
            unit.0,
            -reach,
            self.width as f64 - 1.0 + reach,
        ) || !clip_axis(
            &mut visible,
            a.1,
            unit.1,
            -reach,
            self.height as f64 - 1.0 + reach,
        ) {
            return;
        }
        let at = |d: f64| (a.0 + unit.0 * d, a.1 + unit.1 * d);
        let mut start = visible.start - (phase + visible.start).rem_euclid(pattern.period);
        while start <= visible.end {
            let end = (start + pattern.dash).min(length);
            let segment_start = start.max(0.0);
            if end > segment_start && end >= visible.start {
                self.segment(at(segment_start), at(end), radius);
            }
            start += pattern.period;
        }
    }

    /// Rasterize a rounded capsule. For each row, restrict the candidate pixels
    /// to the portion of the segment near that row, not its full horizontal span.
    fn segment(&mut self, a: Coord, b: Coord, radius: f64) {
        let (a, b) = if a.1 <= b.1 { (a, b) } else { (b, a) };
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let length_sq = dx * dx + dy * dy;
        let reach = radius + 0.5;
        // Skip rows entirely when even the widest possible horizontal span misses.
        if span(a.0.min(b.0) - reach, a.0.max(b.0) + reach, self.width).is_empty() {
            return;
        }
        for y in span(a.1 - reach, b.1 + reach, self.height) {
            let y_offset = y as f64 - a.1;
            let (x0, x1) = if dy == 0.0 {
                (a.0, b.0)
            } else {
                (
                    a.0 + dx * ((y_offset - reach) / dy).clamp(0.0, 1.0),
                    a.0 + dx * ((y_offset + reach) / dy).clamp(0.0, 1.0),
                )
            };
            let columns = span(x0.min(x1) - reach, x0.max(x1) + reach, self.width);
            if columns.is_empty() {
                continue;
            }
            merge(&mut self.rows, y..y + 1);
            merge(&mut self.dirty[y], columns.clone());
            let row = &mut self.coverage[y * self.width..][..self.width];
            for x in columns {
                let x_offset = x as f64 - a.0;
                let t = if length_sq == 0.0 {
                    0.0
                } else {
                    ((x_offset * dx + y_offset * dy) / length_sq).clamp(0.0, 1.0)
                };
                let (rx, ry) = (x_offset - t * dx, y_offset - t * dy);
                let opacity = (reach - (rx * rx + ry * ry).sqrt()).clamp(0.0, 1.0);
                // Union capsules within one gesture before applying the brush alpha.
                // Joins and repeated passes of the same marker do not get darker.
                row[x] = row[x].max((opacity * 255.0).round() as u8);
            }
        }
    }

    fn composite(&mut self, pixels: &mut [u32], [r, g, b]: [u8; 3], opacity: u8) {
        for y in std::mem::take(&mut self.rows) {
            let columns = std::mem::take(&mut self.dirty[y]);
            let row_start = y * self.width;
            for x in columns {
                let i = row_start + x;
                let coverage = std::mem::take(&mut self.coverage[i]);
                if coverage == 0 {
                    continue;
                }
                let a = mul_alpha(coverage, opacity);
                let src = [mul_alpha(b, a), mul_alpha(g, a), mul_alpha(r, a), a];
                let dst = pixels[i];
                pixels[i] = if dst == 0 || a == 255 {
                    u32::from_le_bytes(src)
                } else {
                    let dst = dst.to_le_bytes();
                    u32::from_le_bytes(std::array::from_fn(|channel| {
                        src[channel] + mul_alpha(dst[channel], 255 - a)
                    }))
                };
            }
        }
    }
}

type Coord = (f64, f64);

impl From<Point> for Coord {
    fn from(p: Point) -> Self {
        (f64::from(p.x), f64::from(p.y))
    }
}

struct DashPattern {
    dash: f64,
    period: f64,
    phase: f64,
}

impl DashPattern {
    fn new(width: f64) -> Self {
        Self {
            dash: width * 2.5,
            period: width * 4.5,
            phase: 0.0,
        }
    }
}

fn clip_axis(visible: &mut Range<f64>, origin: f64, direction: f64, min: f64, max: f64) -> bool {
    if direction == 0.0 {
        return min <= origin && origin <= max;
    }
    let enter = (min - origin) / direction;
    let exit = (max - origin) / direction;
    visible.start = visible.start.max(enter.min(exit));
    visible.end = visible.end.min(enter.max(exit));
    visible.start <= visible.end
}

fn ellipse_axes(min: Coord, max: Coord) -> (Coord, Coord) {
    let (rx, ry) = ((max.0 - min.0) / 2.0, (max.1 - min.1) / 2.0);
    ((min.0 + rx, min.1 + ry), (rx, ry))
}

fn ellipse_edges(min: Coord, max: Coord, mut edge: impl FnMut(Coord, Coord)) {
    let (center, (rx, ry)) = ellipse_axes(min, max);
    // Bound chord error to roughly 0.2 physical pixels at normal desktop sizes.
    // Round up to a multiple of four so the path hits the exact extrema.
    let quadrant_steps = ((PI / 4.0 * (rx.max(ry) / 0.4).sqrt()).ceil() as usize).clamp(2, 1024);
    let steps = 4 * quadrant_steps;
    let first = (max.0, center.1);
    let mut last = first;
    for i in 1..steps {
        let (sin, cos) = (2.0 * PI * i as f64 / steps as f64).sin_cos();
        let next = (center.0 + rx * cos, center.1 + ry * sin);
        edge(last, next);
        last = next;
    }
    edge(last, first);
}

fn span(min: f64, max: f64, limit: usize) -> Range<usize> {
    (min.ceil() as usize).min(limit)..((max.floor() + 1.0) as usize).min(limit)
}

fn merge(target: &mut Range<usize>, other: Range<usize>) {
    *target = if target.start == target.end {
        other
    } else {
        target.start.min(other.start)..target.end.max(other.end)
    };
}

fn mul_alpha(value: u8, alpha: u8) -> u8 {
    ((u16::from(value) * u16::from(alpha) + 127) / 255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Brush, Button, Drawing, ShapeStyle, Style, Tool};
    use std::num::NonZeroU8;

    const SIZE: usize = 32;
    const HOLLOW: ShapeStyle = ShapeStyle {
        contour: ShapeContour::Solid,
        fill: ShapeFill::None,
    };

    fn stroke(brush: Brush, rgb: [u8; 3], width: u8, points: &[(i32, i32)]) -> Mark {
        Mark {
            style: Style {
                brush,
                rgb,
                width: NonZeroU8::new(width).unwrap(),
                shape: ShapeStyle::default(),
            },
            geometry: Geometry::Stroke(points.iter().map(|&(x, y)| Point { x, y }).collect()),
        }
    }

    fn pixel(pixels: &[u32], x: usize, y: usize) -> [u8; 4] {
        pixels[y * SIZE + x].to_le_bytes()
    }

    #[test]
    fn filled_spans_match_per_pixel_sampling_at_clipped_and_thin_edges() {
        for shape in [Outline::Rectangle, Outline::Ellipse] {
            for (min, max) in [
                ((-8.0, -5.0), (16.0, 18.0)),
                ((4.0, 2.0), (35.0, 36.0)),
                ((4.0, 9.0), (5.0, 20.0)),
                ((4.0, 9.0), (20.0, 10.0)),
                ((7.0, 8.0), (8.0, 9.0)),
                ((-30.0, -10.0), (-1.0, 20.0)),
            ] {
                let mut mask = Mask::new(SIZE, SIZE, SIZE * SIZE).unwrap();
                mask.fill_shape(shape, min, max);
                let (center, (rx, ry)) = ellipse_axes(min, max);
                for y in 0..SIZE {
                    for x in 0..SIZE {
                        let mut covered = 0.0;
                        for offset in [-0.375, -0.125, 0.125, 0.375] {
                            let sample_y = y as f64 + offset;
                            if sample_y <= min.1 || sample_y >= max.1 {
                                continue;
                            }
                            let (left, right) = match shape {
                                Outline::Rectangle => (min.0, max.0),
                                Outline::Ellipse => {
                                    let dy = (sample_y - center.1) / ry;
                                    let reach = rx * (1.0 - dy * dy).max(0.0).sqrt();
                                    (center.0 - reach, center.0 + reach)
                                }
                            };
                            covered +=
                                (right.min(x as f64 + 0.5) - left.max(x as f64 - 0.5)).max(0.0);
                        }
                        assert_eq!(
                            mask.coverage[y * SIZE + x],
                            (covered * (255.0 / 4.0)).round() as u8,
                            "{shape:?} {min:?}..{max:?} at ({x}, {y})"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn capsule_scan_ranges_match_all_pixel_reference() {
        // Include steep and shallow diagonals, either direction, clipped caps,
        // a point, and a segment whose bounding box intersects but never draws.
        let cases = [
            ((-9.25, -3.5), (41.0, 27.25)),
            ((28.25, -6.0), (8.5, 43.0)),
            ((-6.0, 24.25), (38.0, 24.25)),
            ((31.25, -5.0), (31.25, 29.5)),
            ((-0.75, 3.0), (-0.75, 3.0)),
            ((-13.0, 5.0), (5.0, -13.0)),
            ((38.0, -7.0), (39.0, 42.0)),
        ];
        for (start, end) in cases {
            for (a, b) in [(start, end), (end, start)] {
                for radius in [0.5, 1.5, 4.5] {
                    let mut mask = Mask::new(SIZE, SIZE, SIZE * SIZE).unwrap();
                    mask.segment(a, b, radius);
                    let (dx, dy): (f64, f64) = (b.0 - a.0, b.1 - a.1);
                    let length_sq = dx * dx + dy * dy;
                    for y in 0..SIZE {
                        for x in 0..SIZE {
                            let (px, py) = (x as f64 - a.0, y as f64 - a.1);
                            let projection = px * dx + py * dy;
                            let distance = if projection <= 0.0 {
                                px.hypot(py)
                            } else if projection >= length_sq {
                                (x as f64 - b.0).hypot(y as f64 - b.1)
                            } else {
                                (px * dy - py * dx).abs() / length_sq.sqrt()
                            };
                            let expected =
                                ((radius + 0.5 - distance).clamp(0.0, 1.0) * 255.0).round() as u8;
                            assert_eq!(
                                mask.coverage[y * SIZE + x],
                                expected,
                                "{a:?} -> {b:?}, radius {radius}, pixel ({x}, {y})"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn canvas_rejects_invalid_buffers_without_touching_them() {
        let mark = stroke(Brush::Pen, [255; 3], 2, &[(0, 0), (5, 5)]);
        let mut pixels = [u32::MAX; 4];
        for (width, height) in [(3, 2), (1, 2), (usize::MAX, 2), (0, 4)] {
            let error = render(&mut pixels, width, height, [&mark]).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            assert_eq!(pixels, [u32::MAX; 4]);
        }
        for (width, height) in [(0, usize::MAX), (usize::MAX, 0)] {
            let marks = std::iter::from_fn(|| -> Option<&Mark> {
                panic!("a zero-area canvas must not consume marks")
            });
            render(&mut [], width, height, marks).unwrap();
        }
    }

    #[test]
    fn offscreen_strokes_leave_no_pixels_but_edge_coverage_is_preserved() {
        let mut pixels = [u32::MAX; SIZE * SIZE];
        for brush in [Brush::Pen, Brush::Marker] {
            let left = stroke(brush, [255; 3], 2, &[(-4, i32::MIN), (-4, i32::MAX)]);
            let right = stroke(brush, [255; 3], 2, &[(35, i32::MAX), (35, i32::MIN)]);
            render(&mut pixels, SIZE, SIZE, [&left, &right]).unwrap();
            assert!(pixels.iter().all(|&pixel| pixel == 0));

            let edge = stroke(brush, [255; 3], 2, &[(-1, -4), (-1, 35)]);
            render(&mut pixels, SIZE, SIZE, [&edge]).unwrap();
            assert_eq!(pixel(&pixels, 0, 16), [if brush == Brush::Pen { 128 } else { 54 }; 4]);
            assert_eq!(pixel(&pixels, 4, 16), [0; 4]);
        }
    }

    #[test]
    fn composite_matches_source_over_for_transparent_and_overlapping_pixels() {
        fn scale(value: u8, alpha: u8) -> u8 {
            (f64::from(value) * f64::from(alpha) / 255.0).round() as u8
        }

        let rgb = [225, 87, 13];
        let backgrounds = [
            [0, 0, 0, 0],
            [0, 0, 0, 255],
            [12, 80, 9, 128],
            [128, 128, 128, 128],
            [137, 255, 51, 255],
        ];
        let width = backgrounds.len();
        let mut mask = Mask::new(width, 1, width).unwrap();
        for opacity in [0, 41, 128, 204, 255] {
            for coverage in 0..=u8::MAX {
                let mut pixels = backgrounds.map(u32::from_le_bytes);
                mask.rows = 0..1;
                mask.dirty[0] = 0..width;
                mask.coverage.fill(coverage);
                mask.composite(&mut pixels, rgb, opacity);
                let alpha = scale(coverage, opacity);
                let source = [rgb[2], rgb[1], rgb[0], 255];
                let expected = backgrounds.map(|dst| {
                    u32::from_le_bytes(std::array::from_fn(|i| {
                        scale(source[i], alpha) + scale(dst[i], 255 - alpha)
                    }))
                });
                assert_eq!(pixels, expected, "coverage={coverage}, opacity={opacity}");
                assert!(mask.coverage.iter().all(|&value| value == 0));
            }
        }
    }

    #[test]
    fn marker_blends_once_per_gesture_and_composites_between_gestures() {
        let red = stroke(Brush::Marker, [255, 0, 0], 3, &[(3, 7), (20, 7), (3, 7)]);
        let blue = stroke(Brush::Marker, [0, 0, 255], 3, &[(10, 3), (10, 20)]);
        let mut pixels = [0; SIZE * SIZE];
        render(&mut pixels, SIZE, SIZE, [&red, &blue]).unwrap();
        assert_eq!(pixel(&pixels, 5, 7), [0, 0, 107, 107]);
        assert_eq!(pixel(&pixels, 10, 7), [107, 0, 62, 169]);
        assert_eq!(pixel(&pixels, 10, 15), [107, 0, 0, 107]);
        assert_eq!(pixel(&pixels, 0, 0), [0; 4]);
        assert!(pixels.iter().all(|p| {
            let [b, g, r, a] = p.to_le_bytes();
            [b, g, r].into_iter().all(|c| c <= a)
        }));
    }

    #[test]
    fn marker_uses_selected_dip_width_and_does_not_change_shape_opacity() {
        let marker = stroke(Brush::Marker, [255, 255, 255], 3, &[(10, 10), (22, 10)]);
        let outline = Mark {
            style: Style {
                shape: HOLLOW,
                ..marker.style
            },
            geometry: Geometry::Outline {
                shape: Outline::Rectangle,
                anchor: Point { x: 10, y: 10 },
                end: Point { x: 22, y: 22 },
            },
        };
        let mut pixels = [0; SIZE * SIZE];
        render(&mut pixels, SIZE, SIZE, [&marker]).unwrap();
        assert_eq!(pixel(&pixels, 16, 9)[3], 107);
        assert_eq!(pixel(&pixels, 16, 8)[3], 0);
        pixels.fill(0);
        render_cleared(&mut pixels, SIZE, SIZE, [&marker], 2.25).unwrap();
        assert_eq!(pixel(&pixels, 16, 8)[3], 107);
        assert_eq!(pixel(&pixels, 16, 6)[3], 0);
        render(&mut pixels, SIZE, SIZE, [&outline]).unwrap();
        assert_eq!(pixel(&pixels, 16, 9)[3], 255);
        assert_eq!(pixel(&pixels, 16, 8)[3], 0);
    }

    #[test]
    fn clear_removes_old_pixels_and_strokes_use_saved_style() {
        let narrow = stroke(Brush::Pen, [255, 0, 255], 1, &[(4, 4)]);
        let wide = stroke(Brush::Pen, [0, 255, 0], 5, &[(10, 4)]);
        let mut pixels = [0; SIZE * SIZE];
        render(&mut pixels, SIZE, SIZE, [&narrow, &wide]).unwrap();
        assert_eq!(pixel(&pixels, 4, 4), [255, 0, 255, 255]);
        assert_eq!(pixel(&pixels, 4, 5), [0; 4]);
        assert_eq!(pixel(&pixels, 10, 5), [0, 255, 0, 255]);
        render(&mut pixels, SIZE, SIZE, []).unwrap();
        assert!(pixels.iter().all(|&p| p == 0));
    }

    #[test]
    fn undo_and_redo_restore_the_exact_composite_of_overlapping_marks() {
        let mut drawing = Drawing::default();
        let mut pixels = [0; SIZE * SIZE];
        let marker = Style {
            brush: Brush::Marker,
            rgb: [255, 0, 0],
            width: NonZeroU8::new(2).unwrap(),
            ..Style::default()
        };
        let a = Point { x: 2, y: 16 };
        let b = Point { x: 29, y: 16 };
        assert!(drawing.begin(Button::Primary, Tool::Freehand, marker, a));
        assert_eq!(drawing.release(Button::Primary, b), Some(true));
        render(&mut pixels, SIZE, SIZE, drawing.marks()).unwrap();
        let only_marker = pixels;
        assert_eq!(pixel(&only_marker, 16, 16), [0, 0, 107, 107]);

        let mut selected = Style {
            brush: Brush::Pen,
            rgb: [0, 0, 255],
            width: NonZeroU8::new(4).unwrap(),
            shape: ShapeStyle::default(),
        };
        let start = Point { x: 8, y: 8 };
        let end = Point { x: 24, y: 24 };
        let rectangle = Tool::Outline(Outline::Rectangle);
        assert!(drawing.begin(Button::Secondary, rectangle, selected, start));
        assert!(drawing.drag(end));
        render(&mut pixels, SIZE, SIZE, drawing.marks()).unwrap();
        assert_eq!(pixel(&pixels, 16, 16), [41, 0, 90, 131]);

        // Cancel while B is visible; stale release and capture-loss cannot bring it back.
        assert!(drawing.undo());
        render(&mut pixels, SIZE, SIZE, drawing.marks()).unwrap();
        assert_eq!(pixels, only_marker);
        drawing.finish();
        assert_eq!(drawing.release(Button::Secondary, end), None);
        assert!(!drawing.redo_completed());
        render(&mut pixels, SIZE, SIZE, drawing.marks()).unwrap();
        assert_eq!(pixels, only_marker);

        assert!(drawing.begin(Button::Secondary, rectangle, selected, start));
        assert_eq!(drawing.release(Button::Secondary, end), Some(true));
        render(&mut pixels, SIZE, SIZE, drawing.marks()).unwrap();
        let original = pixels;
        assert_eq!(pixel(&original, 16, 16), [41, 0, 90, 131]);
        assert_eq!(pixel(&original, 13, 7), [204, 0, 0, 204]);
        assert_eq!(pixel(&original, 22, 7), [0; 4]);

        selected.shape = HOLLOW;
        selected.rgb = [0, 255, 0];
        selected.width = NonZeroU8::new(1).unwrap();
        assert!(drawing.undo());
        render(&mut pixels, SIZE, SIZE, drawing.marks()).unwrap();
        assert_eq!(pixels, only_marker);
        assert!(drawing.undo());
        render(&mut pixels, SIZE, SIZE, drawing.marks()).unwrap();
        assert!(pixels.iter().all(|&pixel| pixel == 0));
        assert!(drawing.redo_completed());
        render(&mut pixels, SIZE, SIZE, drawing.marks()).unwrap();
        assert_eq!(pixels, only_marker);
        assert!(drawing.redo_completed());
        render(&mut pixels, SIZE, SIZE, drawing.marks()).unwrap();
        assert_eq!(pixels, original);

        // A completed mark with the new style forks the history rather than restoring B.
        assert!(drawing.undo());
        assert!(drawing.begin(Button::Secondary, rectangle, selected, start));
        assert_eq!(drawing.release(Button::Secondary, end), Some(true));
        assert!(!drawing.redo_completed());
        render(&mut pixels, SIZE, SIZE, drawing.marks()).unwrap();
        assert_eq!(pixel(&pixels, 16, 16), [0, 0, 107, 107]);
        assert_eq!(pixel(&pixels, 13, 8), [0, 255, 0, 255]);
    }

    #[test]
    fn reverse_drag_outlines_are_hollow_and_have_distinct_shapes() {
        for shape in [Outline::Rectangle, Outline::Ellipse] {
            let mark = Mark {
                style: Style {
                    shape: HOLLOW,
                    ..Style::default()
                },
                geometry: Geometry::Outline {
                    shape,
                    anchor: Point { x: 26, y: 22 },
                    end: Point { x: 4, y: 2 },
                },
            };
            let mut pixels = [0; SIZE * SIZE];
            render(&mut pixels, SIZE, SIZE, [&mark]).unwrap();
            assert_eq!(pixel(&pixels, 15, 2)[3], 255);
            assert_eq!(pixel(&pixels, 15, 12), [0; 4]);
            assert_eq!(
                pixel(&pixels, 4, 2)[3],
                if shape == Outline::Rectangle { 255 } else { 0 }
            );
        }
    }

    #[test]
    fn shape_contour_and_fill_render_independently_for_all_combinations() {
        for shape in [Outline::Rectangle, Outline::Ellipse] {
            let (dash_x, dash_y, gap_x, gap_y) = match shape {
                Outline::Rectangle => (9, 3, 18, 4),
                Outline::Ellipse => (29, 18, 21, 27),
            };
            for (contour, edge) in [
                (ShapeContour::Dashed, [16, 96, 192, 204]),
                (ShapeContour::Solid, [20, 120, 240, 255]),
            ] {
                for (fill, center) in [
                    (ShapeFill::Translucent, [3, 19, 39, 41]),
                    (ShapeFill::Solid, [20, 120, 240, 255]),
                    (ShapeFill::None, [0; 4]),
                ] {
                    let mut mark = Mark {
                        style: Style {
                            brush: Brush::Pen,
                            rgb: [240, 120, 20],
                            width: NonZeroU8::new(4).unwrap(),
                            shape: ShapeStyle { contour, fill },
                        },
                        geometry: Geometry::Outline {
                            shape,
                            anchor: Point { x: 4, y: 4 },
                            end: Point { x: 28, y: 28 },
                        },
                    };
                    let case = format!("{shape:?}, {contour:?}, {fill:?}");
                    let mut pixels = [0; SIZE * SIZE];
                    render(&mut pixels, SIZE, SIZE, [&mark]).unwrap();
                    assert_eq!(pixel(&pixels, 16, 16), center, "center: {case}");
                    assert_eq!(pixel(&pixels, dash_x, dash_y), edge, "contour: {case}");
                    assert_eq!(pixel(&pixels, 0, 0), [0; 4], "outside: {case}");
                    let gap_alpha = pixel(&pixels, gap_x, gap_y)[3];
                    match (contour, fill) {
                        (ShapeContour::Solid, _) => assert_eq!(gap_alpha, 255, "{case}"),
                        (_, ShapeFill::None) => assert_eq!(gap_alpha, 0, "{case}"),
                        _ => assert!((1..center[3]).contains(&gap_alpha), "{case}: {gap_alpha}"),
                    }

                    mark.style.brush = Brush::Marker;
                    let mut with_marker = [0; SIZE * SIZE];
                    render(&mut with_marker, SIZE, SIZE, [&mark]).unwrap();
                    assert_eq!(pixels, with_marker, "brush affected shape: {case}");
                }
            }
        }
    }

    #[test]
    fn shape_fills_preserve_blend_or_cover_an_earlier_stroke() {
        let stroke = stroke(Brush::Pen, [30, 60, 90], 4, &[(1, 16), (30, 16)]);
        let mut underlay = [0; SIZE * SIZE];
        render(&mut underlay, SIZE, SIZE, [&stroke]).unwrap();
        assert_eq!(pixel(&underlay, 16, 16), [90, 60, 30, 255]);
        for shape in [Outline::Rectangle, Outline::Ellipse] {
            for contour in [ShapeContour::Dashed, ShapeContour::Solid] {
                for (fill, expected) in [
                    (ShapeFill::None, [90, 60, 30, 255]),
                    // Premultiplied fill [3, 19, 39, 41] plus the earlier
                    // stroke scaled by 214/255 with nearest-integer rounding.
                    (ShapeFill::Translucent, [79, 69, 64, 255]),
                    (ShapeFill::Solid, [20, 120, 240, 255]),
                ] {
                    let figure = Mark {
                        style: Style {
                            rgb: [240, 120, 20],
                            shape: ShapeStyle { contour, fill },
                            ..Style::default()
                        },
                        geometry: Geometry::Outline {
                            shape,
                            anchor: Point { x: 4, y: 4 },
                            end: Point { x: 28, y: 28 },
                        },
                    };
                    let mut pixels = [0; SIZE * SIZE];
                    render(&mut pixels, SIZE, SIZE, [&stroke, &figure]).unwrap();
                    assert_eq!(
                        pixel(&pixels, 16, 16),
                        expected,
                        "{shape:?}/{contour:?}/{fill:?}"
                    );
                    assert_eq!(pixel(&pixels, 1, 16), pixel(&underlay, 1, 16));
                }
            }
        }
    }

    #[test]
    fn changing_shape_style_does_not_change_freehand_pixels() {
        for brush in [Brush::Pen, Brush::Marker] {
            let mut mark = stroke(brush, [207, 108, 5], 3, &[(2, 5), (14, 18), (23, 9)]);
            let mut default_shape = [0; SIZE * SIZE];
            render(&mut default_shape, SIZE, SIZE, [&mark]).unwrap();
            for contour in [ShapeContour::Dashed, ShapeContour::Solid] {
                for fill in [ShapeFill::Translucent, ShapeFill::Solid, ShapeFill::None] {
                    mark.style.shape = ShapeStyle { contour, fill };
                    let mut pixels = [0; SIZE * SIZE];
                    render(&mut pixels, SIZE, SIZE, [&mark]).unwrap();
                    assert_eq!(pixels, default_shape, "{brush:?}, {contour:?}, {fill:?}");
                }
            }
        }
    }

    #[test]
    fn offscreen_points_clip_without_wrapping_and_degenerate_ellipse_renders() {
        let mut mark = stroke(Brush::Pen, [255, 255, 255], 1, &[]);
        mark.style.shape = HOLLOW;
        mark.geometry = Geometry::Outline {
            shape: Outline::Ellipse,
            anchor: Point { x: i32::MIN, y: 2 },
            end: Point { x: i32::MAX, y: 2 },
        };
        let mut pixels = [0; SIZE * SIZE];
        render(&mut pixels, SIZE, SIZE, [&mark]).unwrap();
        assert_eq!(pixel(&pixels, 0, 2)[3], 255);
        assert_eq!(pixel(&pixels, SIZE - 1, 2)[3], 255);
        assert_eq!(pixel(&pixels, SIZE - 1, 3), [0; 4]);
    }

    #[test]
    fn clipping_dashed_shapes_preserves_the_pixels_of_the_uncropped_render() {
        const PAD: usize = 48;
        const WIDE: usize = SIZE + PAD * 2;
        let shift = |p: Point| Point {
            x: p.x + PAD as i32,
            y: p.y + PAD as i32,
        };
        for shape in [Outline::Rectangle, Outline::Ellipse] {
            for fill in [ShapeFill::None, ShapeFill::Translucent, ShapeFill::Solid] {
                for (anchor, end) in [
                    (Point { x: -19, y: 5 }, Point { x: 25, y: 27 }),
                    (Point { x: 8, y: -12 }, Point { x: 46, y: 22 }),
                    (Point { x: 24, y: 45 }, Point { x: -9, y: 10 }),
                ] {
                    let style = Style {
                        shape: ShapeStyle {
                            contour: ShapeContour::Dashed,
                            fill,
                        },
                        ..Style::default()
                    };
                    let mark = |anchor, end| Mark {
                        style,
                        geometry: Geometry::Outline { shape, anchor, end },
                    };
                    let mut small = [0; SIZE * SIZE];
                    let mut wide = vec![0; WIDE * WIDE];
                    render(&mut small, SIZE, SIZE, [&mark(anchor, end)]).unwrap();
                    render(&mut wide, WIDE, WIDE, [&mark(shift(anchor), shift(end))]).unwrap();
                    assert!(small.iter().any(|&pixel| pixel != 0));
                    for (y, row) in small.as_chunks::<SIZE>().0.iter().enumerate() {
                        let start = (PAD + y) * WIDE + PAD;
                        assert_eq!(
                            row,
                            &wide[start..start + SIZE],
                            "{shape:?}, {fill:?}, {anchor:?} -> {end:?}, row {y}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn extreme_dashed_bounds_keep_visible_phase_and_no_fill_for_a_line() {
        let mut mark = Mark {
            style: Style {
                shape: ShapeStyle {
                    contour: ShapeContour::Dashed,
                    fill: ShapeFill::Solid,
                },
                ..Style::default()
            },
            geometry: Geometry::Outline {
                shape: Outline::Rectangle,
                anchor: Point { x: i32::MIN, y: 4 },
                end: Point { x: i32::MAX, y: 24 },
            },
        };
        let mut pixels = [0; SIZE * SIZE];
        render(&mut pixels, SIZE, SIZE, [&mark]).unwrap();
        assert_eq!(pixel(&pixels, 4, 3)[3], 204);
        assert_eq!(pixel(&pixels, 12, 3)[3], 0);
        assert_eq!(pixel(&pixels, 12, 12)[3], 255);

        mark.geometry = Geometry::Outline {
            shape: Outline::Ellipse,
            anchor: Point { x: i32::MIN, y: 4 },
            end: Point { x: i32::MAX, y: 4 },
        };
        render(&mut pixels, SIZE, SIZE, [&mark]).unwrap();
        assert_eq!(pixel(&pixels, 4, 4)[3], 204);
        assert_eq!(pixel(&pixels, 12, 4)[3], 0);
        assert_eq!(pixel(&pixels, 12, 12)[3], 0);
    }

    #[test]
    fn dashed_line_ends_without_a_dot_when_next_dash_has_zero_length() {
        let mark = Mark {
            style: Style {
                shape: ShapeStyle {
                    contour: ShapeContour::Dashed,
                    fill: ShapeFill::None,
                },
                ..Style::default()
            },
            geometry: Geometry::Outline {
                shape: Outline::Ellipse,
                anchor: Point { x: 4, y: 10 },
                end: Point { x: 22, y: 10 },
            },
        };
        let mut pixels = [0; SIZE * SIZE];
        render(&mut pixels, SIZE, SIZE, [&mark]).unwrap();
        assert_eq!(pixel(&pixels, 9, 10)[3], 204);
        assert_eq!(pixel(&pixels, 20, 10)[3], 0);
    }

    #[test]
    fn huge_shapes_clip_to_the_canvas_without_spurious_edges() {
        for shape in [Outline::Rectangle, Outline::Ellipse] {
            let mut mark = Mark {
                style: Style {
                    rgb: [255, 255, 255],
                    ..Style::default()
                },
                geometry: Geometry::Outline {
                    shape,
                    anchor: Point {
                        x: i32::MIN,
                        y: i32::MIN,
                    },
                    end: Point {
                        x: i32::MAX,
                        y: i32::MAX,
                    },
                },
            };
            let mut pixels = [0; SIZE * SIZE];
            render(&mut pixels, SIZE, SIZE, [&mark]).unwrap();
            assert!(
                pixels.iter().all(|p| p.to_le_bytes() == [41; 4]),
                "{shape:?}"
            );
            mark.style.shape.fill = ShapeFill::None;
            render(&mut pixels, SIZE, SIZE, [&mark]).unwrap();
            assert!(pixels.iter().all(|&p| p == 0), "{shape:?}");
        }
    }
}
