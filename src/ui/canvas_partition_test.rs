//! Test-only check of spatial clipping without changing the GPUI rasterizer.
use super::super::{build_paths_with_stroke_fill, stroke_union_contour};
use super::{BG, Capture, HWND, HasWindowHandle, RawWindowHandle};
use crate::core::{Brush, Geometry, Mark, Point, Style};
use gpui::{
    AppContext, Application, Bounds, ContentMask, Context, FillOptions, Path, PathBuilder,
    PathStyle, Pixels, Render, Window, WindowBounds, WindowOptions, canvas, div, point, prelude::*,
    px, rgb, rgba, size,
};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

const VIEW: (i32, i32) = (7200, 4300);
const SIDE: i32 = 256;
const RGBA: u32 = 0xffff_ff6b;
// The partition benchmarks use a synthetic 24-pixel stroke at scale 1,
// preserving both the stress geometry and the measured batch thresholds.
const STRESS_WIDTH: u8 = 24;

struct Region {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

impl Region {
    fn bounds(&self, origin: gpui::Point<Pixels>, scale: f32) -> Bounds<Pixels> {
        let dip = |value: i32| px(value as f32 / scale);
        Bounds {
            origin: origin + point(dip(self.x), dip(self.y)),
            size: size(dip(self.width), dip(self.height)),
        }
    }

    fn intersects(&self, a: Point, b: Point, pad: i32) -> bool {
        let axis = |a: i32, b: i32, low: i32, span: i32| {
            i64::from(a.min(b)) - i64::from(pad) <= i64::from(low) + i64::from(span)
                && i64::from(a.max(b)) + i64::from(pad) >= i64::from(low)
        };
        axis(a.x, b.x, self.x, self.width) && axis(a.y, b.y, self.y, self.height)
    }
}

fn build_partition(
    points: &[Point],
    regions: impl IntoIterator<Item = Region>,
    origin: gpui::Point<Pixels>,
    scale: f32,
) -> Result<Vec<(Bounds<Pixels>, Path<Pixels>)>, String> {
    let pos = |x: f32, y: f32| origin + point(px(x / scale), px(y / scale));
    let radius = f32::from(STRESS_WIDTH) * scale / 2.;
    let pad = radius.ceil() as i32 + 1;
    regions
        .into_iter()
        .filter_map(|region| {
            let centers = points
                .iter()
                .copied()
                .filter(|&p| region.intersects(p, p, pad));
            let segments = points
                .windows(2)
                .map(|p| (p[0], p[1]))
                .filter(|&(a, b)| region.intersects(a, b, pad));
            let builder = PathBuilder::from(stroke_union_contour(centers, segments, radius, pos))
                .with_style(PathStyle::Fill(FillOptions::non_zero()));
            // Keep results for nonempty regions only. A partition error must not be hidden.
            let nonempty = points.windows(2).any(|p| region.intersects(p[0], p[1], pad));
            nonempty.then(|| {
                builder
                    .build()
                    .map(|path| (region.bounds(origin, scale), path))
                    .map_err(|error| error.to_string())
            })
        })
        .collect()
}

// Append-only experiment: keep the original cubic primitives and mask each
// region at paint time. Only the new segment and its endpoint disk add area.
#[test]
#[ignore = "CPU-only partition benchmark, no GUI"]
fn compare_incremental_stroke_partitions() {
    for tile in [48, 64, 96, 128] {
        compare_incremental_stroke_partitions_for_tile(tile, tile, false);
    }
}

#[test]
#[ignore = "CPU-only rectangular partition benchmark, no GUI"]
fn compare_rectangular_stroke_partitions() {
    for rotated in [false, true] {
        for (width, height) in [(96, 48), (48, 96)] {
            compare_incremental_stroke_partitions_for_tile(width, height, rotated);
        }
    }
}

#[test]
#[ignore = "CPU-only tile culling benchmark, no GUI"]
fn compare_culled_stroke_partitions() {
    compare_incremental_stroke_partitions_with_modes(64, 64, false, 4);
}

fn compare_incremental_stroke_partitions_for_tile(width: i32, height: i32, rotated: bool) {
    compare_incremental_stroke_partitions_with_modes(width, height, rotated, 3);
}

fn compare_incremental_stroke_partitions_with_modes(width: i32, height: i32, rotated: bool, modes: usize) {
    use super::{long_stroke_fixtures, sweep_sample_hits};
    use super::super::{stroke_union_path, tessellate_stroke_union};
    use lyon_tessellation::math::Point as LyonPoint;

    const PAD: i32 = 13; // radius 12 plus room for flattening at scale 1
    let pos = |x, y| point(px(x), px(y));
    let fill = FillOptions::non_zero();
    let mesh = |points: &[Point], region: Option<&Region>| {
        let keep = |a, b| region.is_none_or(|r| r.intersects(a, b, PAD));
        let contour = stroke_union_contour(
            points.iter().copied().filter(|&p| keep(p, p)),
            points.windows(2).map(|pair| (pair[0], pair[1])).filter(|&(a, b)| keep(a, b)),
            12., pos,
        ).build();
        tessellate_stroke_union(&contour, &fill).unwrap()
    };
    let build = |points: &[Point], region: Option<&Region>, mode: usize, retain_mesh: bool| {
        let mesh = mesh(points, region);
        let mesh = match mode {
            2 => clip_tile_mesh(mesh, region.unwrap()),
            3 => trim_tile_mesh(mesh, region.unwrap(), true),
            _ => mesh,
        };
        let entries = mesh.indices.len();
        let indexed = mesh.vertices.len();
        (stroke_union_path(&mesh), indexed, entries, retain_mesh.then_some(mesh))
    };
    let empty = || (Path::new(pos(0., 0.)), 0, 0, None);
    let range = |a: i32, b: i32, step: i32| (a - PAD).div_euclid(step)..=(b + PAD).div_euclid(step);
    let region = |x, y| Region { x: x * width, y: y * height, width, height };
    let regions = |points: &[Point]| -> Vec<Region> {
        let xs = points.iter().map(|p| p.x);
        let ys = points.iter().map(|p| p.y);
        range(xs.clone().min().unwrap(), xs.max().unwrap(), width).flat_map(|x| {
            range(ys.clone().min().unwrap(), ys.clone().max().unwrap(), height).map(move |y| region(x, y))
        }).collect()
    };
    let owner = |p: LyonPoint| region((p.x.floor() as i32).div_euclid(width), (p.y.floor() as i32).div_euclid(height));
    let partition_hits = |points: &[Point], p: LyonPoint, mode| {
        let tile = owner(p);
        let mesh = mesh(points, Some(&tile));
        let mesh = match mode {
            2 => clip_tile_mesh(mesh, &tile),
            3 => trim_tile_mesh(mesh, &tile, true),
            _ => mesh,
        };
        sweep_sample_hits(&mesh, p)
    };
    let (left, right) = (width - 44, width + 44);
    let (top, bottom) = (height - 44, height + 44);
    let crossing = [Point { x: left, y: top }, Point { x: right, y: bottom },
        Point { x: left, y: bottom }, Point { x: right, y: top }];
    let crossing_mesh = mesh(&crossing, None);
    for x in [width as f32 - 0.25, width as f32 + 0.25] {
        for y in [height as f32 - 0.3125, height as f32 + 0.3125] {
            let p = LyonPoint::new(x, y);
            assert_eq!(sweep_sample_hits(&crossing_mesh, p), 1);
            for mode in 1..modes { assert_eq!(partition_hits(&crossing, p, mode), 1); }
        }
    }
    for mode in 1..modes {
        assert_eq!(partition_hits(&crossing, LyonPoint::new(left as f32 - 20.125, top as f32 + 0.375), mode), 0);
    }

    // Rotate around the origin rather than transpose: preserve winding and
    // exercise negative tile coordinates without shifting the grid phase.
    for (name, mut points) in long_stroke_fixtures() {
        if rotated {
            for p in &mut points { *p = Point { x: -p.y, y: p.x }; }
        }
        let prefix = &points[..points.len() - 1];
        let tail = (prefix[prefix.len() - 1], points[points.len() - 1]);
        let regions = regions(&points);
        let endpoint = if name == "spaced" { LyonPoint::new(3840.125, 266.375) }
            else { LyonPoint::new(9.125, 206.375) };
        let endpoint = if rotated { LyonPoint::new(-endpoint.y, endpoint.x) } else { endpoint };
        let tile = owner(endpoint);
        let endpoint_tile = regions.iter().position(|r| (r.x, r.y) == (tile.x, tile.y)).unwrap();
        let mut samples = vec![[Duration::ZERO; 3]; modes];
        let mut counts = vec![(0usize, 0usize); modes];
        let mut dirty_total = 0;
        for repeat in 0..3 {
            for shift in 0..modes {
                let mode = (repeat + shift) % modes;
                if mode == 0 {
                    let mut cached = build(prefix, None, 0, false);
                    let start = Instant::now();
                    // Match StrokePaths::sync: discard the obsolete path first.
                    drop(std::mem::replace(&mut cached, empty()));
                    cached = build(&points, None, 0, false);
                    samples[0][repeat] = start.elapsed();
                    counts[0] = (cached.1, cached.2);
                    std::hint::black_box(&cached.0);
                } else {
                    let mut tiles: Vec<_> = regions.iter().enumerate().map(|(i, r)| {
                        build(prefix, Some(r), mode, i == endpoint_tile)
                    }).collect();
                    assert_eq!(sweep_sample_hits(tiles[endpoint_tile].3.as_ref().unwrap(), endpoint), 0);
                    let start = Instant::now();
                    let mut dirty = 0;
                    for (i, (r, tile)) in regions.iter().zip(&mut tiles).enumerate() {
                        if r.intersects(tail.0, tail.1, PAD) {
                            drop(std::mem::replace(tile, empty()));
                            *tile = build(&points, Some(r), mode, i == endpoint_tile);
                            dirty += 1;
                        }
                    }
                    samples[mode][repeat] = start.elapsed();
                    assert!(dirty > 0 && dirty < regions.len());
                    assert_eq!(sweep_sample_hits(tiles[endpoint_tile].3.as_ref().unwrap(), endpoint), 1);
                    dirty_total = dirty;
                    counts[mode] = (tiles.iter().map(|tile| tile.1).sum(), tiles.iter().map(|tile| tile.2).sum());
                    std::hint::black_box(&tiles);
                }
            }
        }
        for (path, expected) in [(prefix, 0), (points.as_slice(), 1)] {
            assert_eq!(sweep_sample_hits(&mesh(path, None), endpoint), expected);
        }
        for row in &mut samples { row.sort_unstable(); }
        let buffer_mib: Vec<_> = counts.iter().map(|&(_, entries)| entries.next_power_of_two() * 104 >> 20).collect();
        eprintln!("{name} tile={width}x{height} rotated={rotated}: dirty={dirty_total}/{}; samples={samples:?}; counts={counts:?}; rounded batch MiB={buffer_mib:?}", regions.len());
    }
}

// Test-only lifecycle model. Tile coordinates are physical pixels; the viewport
// is part of the cache key because Lyon flattens in logical coordinates.
mod cull_lifecycle {
    use super::*;
    use crate::core::{Button, Drawing, Tool};
    use lyon_tessellation::{VertexBuffers, math::Point as LyonPoint};
    use std::collections::{BTreeMap, BTreeSet};
    use super::super::super::{stroke_union_path, tessellate_stroke_union};
    use super::super::sweep_sample_hits;

    const TILE: i32 = 64;
    const PAD: i32 = 13;
    type Key = (i32, i32);
    type Viewport = (gpui::Point<Pixels>, f32);
    type Mesh = VertexBuffers<LyonPoint, u32>;

    fn tile((x, y): Key) -> Region {
        Region { x: x * TILE, y: y * TILE, width: TILE, height: TILE }
    }

    const MAX_TILES: usize = 4096;
    const MAX_CANDIDATES: usize = 32_768;
    // Keep extreme coordinates out of the f32 geometry and bound key arithmetic.
    const MAX_COORD: i64 = 1 << 20;
    const STEP: i64 = TILE as i64;
    const HALO: i64 = PAD as i64;

    struct Corridor {
        major: i64,
        minor: i64,
        span: i64,
        rise: i64,
        swapped: bool,
    }

    fn cell_range(lo: i64, hi: i64) -> std::ops::RangeInclusive<i64> {
        // Closed bounds: a tile ending at lo also touches the halo.
        (lo - 1).div_euclid(STEP)..=hi.div_euclid(STEP)
    }

    impl Corridor {
        fn new(a: Point, b: Point) -> Self {
            let (ax, ay, bx, by) = (i64::from(a.x), i64::from(a.y), i64::from(b.x), i64::from(b.y));
            let swapped = (by - ay).abs() > (bx - ax).abs();
            let (mut a, mut b) = if swapped { ((ay, ax), (by, bx)) } else { ((ax, ay), (bx, by)) };
            if a.0 > b.0 { std::mem::swap(&mut a, &mut b); }
            Self { major: a.0, minor: a.1, span: b.0 - a.0, rise: b.1 - a.1, swapped }
        }

        fn major_cells(&self) -> std::ops::RangeInclusive<i64> {
            cell_range(self.major - HALO, self.major + self.span + HALO)
        }

        fn minor_cells(&self, column: i64) -> std::ops::RangeInclusive<i64> {
            let lo = (column * STEP - HALO - self.major).clamp(0, self.span);
            let hi = ((column + 1) * STEP + HALO - self.major).clamp(0, self.span);
            // Exact rational interpolation (widen the product for i32 extremes).
            let span = i128::from(self.span.max(1));
            let numer = |u| i128::from(self.rise) * i128::from(u);
            let (a, b) = (numer(lo), numer(hi));
            let floor = a.min(b).div_euclid(span) as i64;
            let ceil = -((-a.max(b)).div_euclid(span) as i64);
            cell_range(self.minor + floor - HALO, self.minor + ceil + HALO)
        }

        fn touches(&self, (x, y): Key) -> bool {
            let (major, minor) = if self.swapped { (y, x) } else { (x, y) };
            self.major_cells().contains(&i64::from(major))
                && self.minor_cells(i64::from(major)).contains(&i64::from(minor))
        }

        fn keys(&self) -> impl Iterator<Item = Key> + '_ {
            self.major_cells().flat_map(move |major| self.minor_cells(major).map(move |minor| {
                let pair = (i32::try_from(major).unwrap(), i32::try_from(minor).unwrap());
                if self.swapped { (pair.1, pair.0) } else { pair }
            }))
        }
    }

    fn tile_mesh(points: &[Point], key: Key, (origin, scale): Viewport, width: u8) -> Mesh {
        let region = tile(key);
        let mesh = tessellate_stroke_union(&stroke_union_contour(
            points.iter().copied().filter(|&p| region.intersects(p, p, PAD)),
            points.windows(2).map(|p| (p[0], p[1])).filter(|&(a, b)| Corridor::new(a, b).touches(key)),
            f32::from(width) * scale / 2., |x, y| origin + point(px(x / scale), px(y / scale)),
        ).build(), &FillOptions::non_zero()).unwrap();
        // Cull in the same logical coordinate space used by the path. The tile
        // culling helper otherwise assumes input and bounds share pixel units.
        let bounds = region.bounds(origin, scale);
        let min: LyonPoint = bounds.origin.into();
        let max: LyonPoint = (bounds.origin + point(bounds.size.width, bounds.size.height)).into();
        trim_mesh(mesh, [min.x, max.x, min.y, max.y], None)
    }

    #[derive(Default)]
    struct ActiveTiles {
        snapshot: Option<(Viewport, Style, Vec<Point>)>,
        tiles: BTreeMap<Key, (Mesh, Path<Pixels>)>,
    }

    #[derive(Debug, PartialEq, Eq)]
    enum UseFullStroke { UnsupportedCoordinates, TileBudget }

    impl ActiveTiles {
        fn sync(&mut self, drawing: &Drawing, viewport: Viewport) -> Result<BTreeSet<Key>, UseFullStroke> {
            let result = self.try_sync(drawing, viewport);
            if result.is_err() { *self = Self::default(); }
            result
        }

        fn try_sync(&mut self, drawing: &Drawing, viewport: Viewport) -> Result<BTreeSet<Key>, UseFullStroke> {
            let active = if drawing.has_gesture() { drawing.marks().last() } else { None };
            self.sync_mark(active, viewport)
        }

        fn sync_mark(&mut self, mark: Option<&Mark>, viewport: Viewport) -> Result<BTreeSet<Key>, UseFullStroke> {
            let Some(Mark { style, geometry: Geometry::Stroke(points) }) = mark.filter(|m| {
                m.style.brush == Brush::Marker && matches!(m.style.width.get(), 8 | STRESS_WIDTH)
                    && f32::from(m.style.width.get()) * viewport.1 <= 24.
            }) else {
                *self = Self::default();
                return Ok(BTreeSet::new());
            };
            if points.len() < 2 {
                *self = Self::default(); // short dot stays on the existing path
                return Ok(BTreeSet::new());
            }
            if points.iter().any(|p| i64::from(p.x).abs() > MAX_COORD || i64::from(p.y).abs() > MAX_COORD) {
                return Err(UseFullStroke::UnsupportedCoordinates);
            }
            let existing = match &self.snapshot {
                Some((view, old_style, old)) if *view == viewport && old_style == style && points.starts_with(old) => old.len(),
                _ => {
                    self.tiles.clear();
                    0
                }
            };
            let dirty = self.plan_dirty(&points[existing.saturating_sub(1)..])?;
            for &key in &dirty {
                let mesh = tile_mesh(points, key, viewport, style.width.get());
                if mesh.indices.is_empty() {
                    self.tiles.remove(&key);
                } else {
                    let path = stroke_union_path(&mesh);
                    self.tiles.insert(key, (mesh, path));
                }
            }
            self.snapshot = Some((viewport, *style, points.to_vec()));
            Ok(dirty)
        }

        fn plan_dirty(&self, points: &[Point]) -> Result<BTreeSet<Key>, UseFullStroke> {
            let mut dirty = BTreeSet::new();
            let mut candidates = 0;
            let mut total = self.tiles.len();
            for pair in points.windows(2) {
                for key in Corridor::new(pair[0], pair[1]).keys() {
                    candidates += 1;
                    if dirty.insert(key) && !self.tiles.contains_key(&key) { total += 1; }
                    if total > MAX_TILES || candidates > MAX_CANDIDATES {
                        return Err(UseFullStroke::TileBudget);
                    }
                }
            }
            Ok(dirty)
        }
    }

    const PIXEL_SIDE: usize = 144;
    const ALIGN_TAG: u32 = 0x3b9571;
    const ALIGN_Y: i32 = 80;
    const FRAME_TAGS: [u32; 6] = [0x8e1630, 0x8e1640, 0x8e1650, 0x8e1660, 0x8e1670, 0x8e1680];
    const STROKE: [Point; 5] = [
        Point { x: -38, y: -24 }, Point { x: 38, y: 24 },
        Point { x: -38, y: 24 }, Point { x: 38, y: -24 }, Point { x: 49, y: -46 },
    ];
    const UP: Point = Point { x: 27, y: -53 };

    fn fixture_style() -> Style {
        Style { brush: Brush::Marker, width: STRESS_WIDTH.try_into().unwrap(), rgb: [255; 3], ..Style::default() }
    }

    const HISTORY: [Point; 2] = [Point { x: -53, y: 55 }, Point { x: -27, y: 55 }];
    const HISTORY_RGB: u32 = 0xed4040;

    struct CacheFixtureModel {
        drawing: Drawing,
        cache: TileHistory,
        applied: Option<usize>,
    }

    impl CacheFixtureModel {
        fn new() -> Self {
            Self { drawing: Drawing::default(), cache: TileHistory::default(), applied: None }
        }

        fn advance(&mut self, phase: usize, view: Viewport) {
            if let Some(initial) = self.cache.viewport {
                assert_eq!(view, initial, "the pixel fixture viewport must stay fixed");
            }
            if self.applied == Some(phase) { return; }
            assert_eq!(phase, self.applied.map_or(0, |p| p + 1));
            match phase {
                0 => {
                    assert!(self.drawing.begin(Button::Primary, Tool::Freehand, Style::default(), HISTORY[0]));
                    assert_eq!(self.drawing.release(Button::Primary, HISTORY[1]), Some(true));
                    let marks: Vec<_> = self.drawing.marks().cloned().collect();
                    self.cache.sync_completed(&marks, view);
                    assert!(self.drawing.begin(Button::Primary, Tool::Freehand, fixture_style(), STROKE[0]));
                    for &p in &STROKE[1..4] { assert!(self.drawing.drag(p)); }
                }
                1 | 3 => { self.cache.active.sync(&self.drawing, view).unwrap(); }
                2 => assert!(self.drawing.drag(STROKE[4])),
                4 => {
                    let Some((true, Some(rebuilt))) = self.cache.release(&mut self.drawing, Button::Primary, UP, view)
                        else { panic!("fixture release must transfer tiles and append Up") };
                    assert!(rebuilt > 0);
                    assert!(self.cache.active.tiles.is_empty());
                    assert_eq!(self.cache.history.len(), 2);
                }
                5 => {}
                _ => unreachable!(),
            }
            self.applied = Some(phase);
        }

        fn tiles_to_paint(&self, phase: usize) -> Option<&ActiveTiles> {
            match phase {
                1 | 3 => Some(&self.cache.active),
                5 => match &self.cache.history[1].1 {
                    StoredStroke::Tiled(tiles) => Some(tiles),
                    StoredStroke::Whole(_) => panic!("expected transferred tiles in the last frame"),
                },
                _ => None,
            }
        }
    }

    struct CacheFixture {
        phase: Rc<Cell<usize>>,
        model: Rc<std::cell::RefCell<CacheFixtureModel>>,
    }

    impl Render for CacheFixture {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let phase = self.phase.get();
            let model = self.model.clone();
            div().size_full().bg(rgb(BG)).child(canvas(|_, _, _| (), move |bounds, (), w, _| {
                let mut model = model.borrow_mut();
                let view = (bounds.center(), w.scale_factor());
                assert_eq!(view.1, 1., "this pixel fixture requires 96 DPI");
                model.advance(phase, view);
                let StoredStroke::Whole(history) = &model.cache.history[0].1 else {
                    panic!("fixture history must retain its whole path");
                };
                for (path, color) in history { w.paint_path(path.clone(), rgba(*color)); }
                if let Some(cache) = model.tiles_to_paint(phase) {
                    assert!(!cache.tiles.is_empty());
                    for (&key, (_, path)) in &cache.tiles {
                        let bounds = tile(key).bounds(view.0, view.1);
                        w.with_content_mask(Some(ContentMask { bounds }), |w| w.paint_path(path.clone(), rgba(RGBA)));
                    }
                } else {
                    let expected = Mark {
                        style: fixture_style(),
                        geometry: Geometry::Stroke(STROKE.into_iter().chain([UP]).collect()),
                    };
                    let mark = if phase == 4 { &expected } else { model.drawing.marks().last().unwrap() };
                    let paths = build_paths_with_stroke_fill(mark, view.0, view.1, FillOptions::non_zero());
                    assert_eq!(paths.len(), 1);
                    for (path, color) in paths { w.paint_path(path, rgba(color)); }
                }
                // A one-pixel fiducial verifies both axes independently of the frame tag.
                w.paint_quad(gpui::fill(Bounds {
                    origin: view.0 + point(px(0.), px(ALIGN_Y as f32)),
                    size: size(px(1.), px(1.)),
                }, rgb(ALIGN_TAG)));
                w.paint_quad(gpui::fill(Bounds {
                    origin: bounds.origin + point(bounds.size.width * 0.875 - px(6.), bounds.size.height * 0.875 - px(6.)),
                    size: size(px(12.), px(12.)),
                }, rgb(FRAME_TAGS[phase])));
            }).size_full())
        }
    }

    #[derive(Default, Debug, PartialEq, Eq)]
    struct PixelDiff { total: usize, seam: usize }

    fn pixel_diff(reference: &[u32], actual: &[u32], side: usize) -> PixelDiff {
        assert_eq!(reference.len(), side * side);
        assert_eq!(actual.len(), reference.len());
        let mut diff = PixelDiff::default();
        for (i, (a, b)) in reference.iter().zip(actual).enumerate() {
            if a != b {
                diff.total += 1;
                let (x, y) = (i % side, i / side);
                if x.abs_diff(side / 2) <= 2 || y.abs_diff(side / 2) <= 2 { diff.seam += 1; }
            }
        }
        diff
    }

    fn pixel_at(pixels: &[u32], x: i32, y: i32) -> u32 {
        let mid = PIXEL_SIDE as i32 / 2;
        pixels[(y + mid) as usize * PIXEL_SIDE + (x + mid) as usize]
    }

    fn fixture_pixels_match(pixels: &[u32], phase: usize) -> bool {
        // Independently established once-blended white marker RGB on BG.
        let arm = pixel_at(pixels, -28, -18);
        let expected = 0x8295a4_u32;
        let channels_match = arm.to_be_bytes().into_iter().zip(expected.to_be_bytes())
            .all(|(actual, expected)| actual.abs_diff(expected) <= 2);
        let cap = |x, y, visible| pixel_at(pixels, x, y) == if visible { arm } else { BG };
        channels_match && pixel_at(pixels, 0, 0) == arm && pixel_at(pixels, -58, 54) == BG
            && pixel_at(pixels, -40, 55) == HISTORY_RGB
            && cap(49, -46, phase >= 2) && cap(27, -53, phase >= 4)
    }

    // Test-owned window only; sample RGB in memory. Do not run on the work host.
    struct CachePixelProbe {
        cap: Capture,
        phase: Rc<Cell<usize>>,
        baseline: Vec<u32>,
        dimensions: Option<(i32, i32, f32)>,
        passed: Rc<Cell<bool>>,
        deadline: Instant,
    }

    impl CachePixelProbe {
        fn next(mut self, w: &mut Window) {
            const COUNT: usize = PIXEL_SIDE * PIXEL_SIDE;
            w.on_next_frame(move |w, cx| {
                let phase = self.phase.get();
                let frame = self.cap.sample(|x, y| std::array::from_fn::<_, { COUNT + 2 }, _>(|i| {
                    if i == COUNT { (x + 3 * x / 4, y + 3 * y / 4) }
                    else if i == COUNT + 1 { (x, y + ALIGN_Y) }
                    else {
                        let mid = PIXEL_SIDE as i32 / 2;
                        (x + (i % PIXEL_SIDE) as i32 - mid, y + (i / PIXEL_SIDE) as i32 - mid)
                    }
                })).unwrap();
                if let Some((x, y, colors)) = frame && colors[COUNT] == FRAME_TAGS[phase] {
                    let dimensions = (x, y, w.scale_factor());
                    assert_eq!(*self.dimensions.get_or_insert(dimensions), dimensions);
                    assert_eq!(colors[COUNT + 1], ALIGN_TAG, "WGC center does not match the canvas center");
                    let pixels = &colors[..COUNT];
                    assert!(fixture_pixels_match(pixels, phase), "unexpected marker or background RGB in phase {phase}");
                    if phase % 2 == 0 { self.baseline = pixels.to_vec(); }
                    else {
                        let diff = pixel_diff(&self.baseline, pixels, PIXEL_SIDE);
                        eprintln!("active cache pixel comparison phase={phase} scale={} {diff:?}", dimensions.2);
                        assert_eq!(diff, PixelDiff::default(), "frame mismatch in phase {phase}");
                    }
                    if phase == FRAME_TAGS.len() - 1 {
                        self.passed.set(true);
                        cx.quit();
                        return;
                    }
                    self.phase.set(phase + 1);
                }
                if Instant::now() >= self.deadline {
                    eprintln!("active cache pixel probe timed out at phase {phase}");
                    cx.quit();
                    return;
                }
                self.next(w);
            });
            w.refresh();
        }
    }

    #[test]
    fn active_cache_fixture_paints_transferred_history_after_release() {
        let view = (point(px(0.), px(0.)), 1.);
        let mut model = CacheFixtureModel::new();
        let sample = LyonPoint::new(27.125, -53.375);
        let key = (0, -1);
        for phase in 0..6 {
            model.advance(phase, view);
            model.advance(phase, view); // repeated paints must not replay input
            let expected_tiles = matches!(phase, 1 | 3 | 5);
            assert_eq!(model.tiles_to_paint(phase).is_some(), expected_tiles);
            assert_eq!(model.drawing.has_gesture(), phase < 4);
            assert_eq!(model.cache.history.len(), if phase < 4 { 1 } else { 2 });
            assert!(matches!(&model.cache.history[0].0.geometry,
                Geometry::Stroke(points) if points == &HISTORY));
            if let Some(tiles) = model.tiles_to_paint(phase) {
                let hits = tiles.tiles.get(&key).map_or(0, |(mesh, _)| sweep_sample_hits(mesh, sample));
                assert_eq!(hits, usize::from(phase == 5), "Up cap coverage in phase {phase}");
            }
        }
        assert!(model.cache.active.tiles.is_empty());
        assert!(matches!(&model.cache.history[1].0.geometry,
            Geometry::Stroke(points) if points.iter().copied().eq(STROKE.into_iter().chain([UP]))));
    }

    #[test]
    fn active_cache_pixel_diff_distinguishes_seam_and_off_seam_changes() {
        let reference = vec![BG; 64];
        assert_eq!(pixel_diff(&reference, &reference, 8), PixelDiff::default());
        let mut actual = reference.clone();
        actual[4 * 8 + 4] = 0x93a4b1;
        assert_eq!(pixel_diff(&reference, &actual, 8), PixelDiff { total: 1, seam: 1 });
        actual[0] = 0x93a4b1;
        assert_eq!(pixel_diff(&reference, &actual, 8), PixelDiff { total: 2, seam: 1 });
    }

    #[test]
    fn active_cache_fixture_rejects_premature_caps_and_double_blending() {
        const INK: u32 = 0x8295a4;
        const DOUBLE_INK: u32 = 0xb6c1ca;
        let mut pixels = vec![BG; PIXEL_SIDE * PIXEL_SIDE];
        let set = |pixels: &mut [u32], x: i32, y: i32, color| {
            let m = PIXEL_SIDE as i32 / 2;
            pixels[(y + m) as usize * PIXEL_SIDE + (x + m) as usize] = color;
        };
        set(&mut pixels, -28, -18, INK);
        set(&mut pixels, 0, 0, INK);
        assert!(!fixture_pixels_match(&pixels, 0), "missing completed mark");
        set(&mut pixels, -40, 55, HISTORY_RGB);
        assert!(fixture_pixels_match(&pixels, 0));
        assert!(!fixture_pixels_match(&pixels, 2));
        set(&mut pixels, 49, -46, 0x556677);
        assert!(!fixture_pixels_match(&pixels, 0));
        set(&mut pixels, 49, -46, INK);
        assert!(fixture_pixels_match(&pixels, 2));
        assert!(!fixture_pixels_match(&pixels, 4));
        set(&mut pixels, 27, -53, INK);
        assert!(fixture_pixels_match(&pixels, 4));
        set(&mut pixels, 0, 0, DOUBLE_INK);
        assert!(!fixture_pixels_match(&pixels, 4));
        set(&mut pixels, -28, -18, DOUBLE_INK);
        assert!(!fixture_pixels_match(&pixels, 4));
    }

    #[test]
    #[ignore = "opens and captures a synthetic GPUI window; only on an authorized stand"]
    fn compare_active_tile_cache_pixels_in_window() {
        assert_eq!(std::env::var("HIGHLIGHT_AUTHORIZED_TILE_PIXEL_PROBE").as_deref(), Ok("1"));
        let passed = Rc::new(Cell::new(false));
        let result = passed.clone();
        Application::new().run(move |cx| {
            cx.open_window(WindowOptions {
                titlebar: None,
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(320.), px(240.)), cx))),
                ..Default::default()
            }, move |w, cx| {
                let phase = Rc::new(Cell::new(0));
                let render_phase = phase.clone();
                w.on_next_frame(move |w, _| {
                    let RawWindowHandle::Win32(raw) = w.window_handle().unwrap().as_raw() else { unreachable!() };
                    CachePixelProbe {
                        cap: Capture::new(HWND(raw.hwnd.get() as _)).unwrap(), phase,
                        baseline: Vec::new(), dimensions: None, passed: result,
                        deadline: Instant::now() + Duration::from_secs(8),
                    }.next(w);
                });
                cx.new(|_| CacheFixture {
                    phase: render_phase,
                    model: Rc::new(std::cell::RefCell::new(CacheFixtureModel::new())),
                })
            }).unwrap();
        });
        assert!(passed.get(), "pixel probe did not observe all six tagged frames");
    }

    // Exhaustive rectangular candidates for the small test fixtures only.
    fn box_keys(a: Point, b: Point) -> impl Iterator<Item = Key> {
        let cells = |u: i32, v: i32| cell_range(i64::from(u.min(v)) - HALO, i64::from(u.max(v)) + HALO);
        cells(a.x, b.x).flat_map(move |x| cells(a.y, b.y).map(move |y| (x as i32, y as i32)))
    }

    fn assert_matches_cold(cache: &ActiveTiles, points: &[Point], view: Viewport) {
        let min = Point { x: points.iter().map(|p| p.x).min().unwrap(), y: points.iter().map(|p| p.y).min().unwrap() };
        let max = Point { x: points.iter().map(|p| p.x).max().unwrap(), y: points.iter().map(|p| p.y).max().unwrap() };
        for key in box_keys(min, max) {
            let cold = tile_mesh(points, key, view, cache.snapshot.as_ref().unwrap().1.width.get());
            if cold.indices.is_empty() {
                assert!(!cache.tiles.contains_key(&key), "unexpected cached tile {key:?}");
            } else {
                let (mesh, path) = &cache.tiles[&key];
                assert_eq!(mesh.indices, cold.indices, "indices in {key:?}");
                assert_eq!(mesh.vertices, cold.vertices, "vertices in {key:?}");
                assert_eq!(super::super::gpui_path_vertex_count(path), cold.indices.len());
            }
        }
        assert!(cache.tiles.keys().all(|key| box_keys(min, max).any(|candidate| candidate == *key)));
    }

    // Independent segment vs expanded rectangle oracle for small integer fixtures.
    fn intersects_expanded_tile(a: Point, b: Point, key: Key) -> bool {
        let r = tile(key);
        let mut enter: f64 = 0.;
        let mut exit: f64 = 1.;
        for (start, end, low) in [(a.x, b.x, r.x), (a.y, b.y, r.y)] {
            let low = f64::from(low - PAD);
            let high = low + f64::from(TILE + 2 * PAD);
            let start = f64::from(start);
            let delta = f64::from(end) - start;
            if delta == 0. {
                if !(low..=high).contains(&start) { return false; }
            } else {
                let (p, q) = ((low - start) / delta, (high - start) / delta);
                enter = enter.max(p.min(q));
                exit = exit.min(p.max(q));
            }
        }
        enter <= exit
    }

    #[test]
    fn tile_corridor_is_conservative_and_linear_on_a_diagonal() {
        let fixtures = [-129, -77, -64, -51, -13, 0, 13, 51, 64, 77, 129];
        for (i, &x) in fixtures.iter().enumerate() {
            for (j, &y) in fixtures.iter().enumerate() {
                let a = Point { x, y };
                let b = Point { x: fixtures[j], y: fixtures[fixtures.len() - 1 - i] };
                let keys: BTreeSet<_> = Corridor::new(a, b).keys().collect();
                assert!(Corridor::new(b, a).keys().collect::<BTreeSet<_>>() == keys);
                for key in box_keys(a, b) {
                    if intersects_expanded_tile(a, b, key) {
                        assert!(keys.contains(&key), "missing tile {key:?} for {a:?} → {b:?}");
                    }
                    assert_eq!(keys.contains(&key), Corridor::new(a, b).touches(key));
                }
            }
        }
        let a = Point { x: -16_384, y: -16_384 };
        let b = Point { x: 16_384, y: 16_384 };
        let corridor = Corridor::new(a, b);
        let count = corridor.keys().count();
        let old = box_keys(a, b).count();
        assert!(count <= 4 * corridor.major_cells().count());
        assert!(count * 100 < old);
        eprintln!("diagonal: {old} box candidates → {count} corridor candidates");

        // Full i32 subtraction and interpolation are valid even where rendering
        // falls back. Sample interior and both ends without enumerating the span.
        let a = Point { x: i32::MIN, y: i32::MIN };
        let b = Point { x: i32::MAX, y: i32::MAX };
        let extreme = Corridor::new(a, b);
        for cell in [i32::MIN.div_euclid(TILE), -1, 0, i32::MAX.div_euclid(TILE)] {
            assert!(extreme.touches((cell, cell)));
        }
        assert!(!extreme.touches((0, -10)));
    }

    #[test]
    fn culled_active_tile_cache_requests_full_stroke_without_partial_tiles() {
        let view = (point(px(0.), px(0.)), 1.);
        let style = Style { brush: Brush::Marker, width: 8.try_into().unwrap(), ..Style::default() };
        for (end, reason) in [
            (Point { x: i32::MIN, y: i32::MAX }, UseFullStroke::UnsupportedCoordinates),
            (Point { x: MAX_COORD as i32, y: MAX_COORD as i32 }, UseFullStroke::TileBudget),
        ] {
            let mut cache = ActiveTiles::default();
            let mut drawing = Drawing::default();
            assert!(drawing.begin(Button::Primary, Tool::Freehand, style, Point { x: 8, y: 24 }));
            assert!(drawing.drag(Point { x: 30, y: 24 }));
            assert!(!cache.sync(&drawing, view).unwrap().is_empty());
            assert!(!cache.tiles.is_empty());
            assert!(drawing.drag(end));
            assert_eq!(cache.sync(&drawing, view), Err(reason));
            assert!(cache.tiles.is_empty() && cache.snapshot.is_none());
            assert!(matches!(drawing.marks().last().map(|m| &m.geometry),
                Some(Geometry::Stroke(points)) if points.last() == Some(&end)));
        }
    }

    #[test]
    fn tile_candidate_budget_counts_repeated_visits_not_just_distinct_tiles() {
        let a = Point { x: 24, y: 24 };
        let b = Point { x: 31, y: 24 };
        assert!(Corridor::new(a, b).keys().eq([(0, 0)]));
        let points: Vec<_> = [a, b].into_iter().cycle().take(MAX_CANDIDATES + 2).collect();
        // Exercise the planner only: a mutation removing the candidate limit
        // must fail the assertion, not enter an expensive tessellation.
        let cache = ActiveTiles::default();
        assert!(cache.plan_dirty(&points[..MAX_CANDIDATES + 1]).unwrap().into_iter().eq([(0, 0)]));
        assert_eq!(cache.plan_dirty(&points), Err(UseFullStroke::TileBudget));
    }

    #[test]
    #[ignore = "CPU-only comparison of full and lazy cache updates, no GUI"]
    fn compare_actual_active_tile_cache_update() {
        use super::super::{gpui_path_vertex_count, long_stroke_fixtures};
        use super::super::super::{StrokePaths, coarse_stroke_comparison};
        assert!(!coarse_stroke_comparison());
        let view = (point(px(0.), px(0.)), 1.);
        let style = fixture_style();
        for (name, points) in long_stroke_fixtures() {
            assert_eq!(points.len(), 2048);
            let endpoint = if name == "spaced" { LyonPoint::new(3840.125, 266.375) }
                else { LyonPoint::new(9.125, 206.375) };
            let key = ((endpoint.x.floor() as i32).div_euclid(TILE), (endpoint.y.floor() as i32).div_euclid(TILE));
            let mut samples = [[Duration::ZERO; 3]; 2];
            let mut counts = None;
            for repeat in 0..3 {
                // Keep only one pair of warmed caches live at a time.
                let mut drawing = Drawing::default();
                assert!(drawing.begin(Button::Primary, Tool::Freehand, style, points[0]));
                for &p in &points[1..2047] { assert!(drawing.drag(p)); }
                let before: Vec<_> = drawing.marks().cloned().collect();
                let mut full = StrokePaths::default();
                let mut tiled = ActiveTiles::default();
                assert_eq!(full.sync(&before, view.0, view.1), 0);
                tiled.sync(&drawing, view).unwrap();
                assert_eq!(tiled.tiles.get(&key).map_or(0, |(mesh, _)| sweep_sample_hits(mesh, endpoint)), 0);
                assert!(drawing.drag(points[2047]));
                let after: Vec<_> = drawing.marks().cloned().collect();
                for mode in if repeat == 1 { [1, 0] } else { [0, 1] } {
                    let start = Instant::now();
                    if mode == 0 {
                        let reused = full.sync(&after, view.0, view.1);
                        samples[mode][repeat] = start.elapsed();
                        assert_eq!(reused, 0);
                    } else {
                        let result = tiled.sync(&drawing, view);
                        samples[mode][repeat] = start.elapsed();
                        assert!(result.unwrap().contains(&key));
                    }
                }
                assert_eq!(full.paths[0].0, after[0]);
                let [base] = full.paths[0].1.as_slice() else { panic!("expected one full path") };
                let tiles = &tiled.tiles;
                assert_eq!(sweep_sample_hits(&tiles[&key].0, endpoint), 1);
                let entries = [gpui_path_vertex_count(&base.0), tiles.values().map(|(_, path)| gpui_path_vertex_count(path)).sum()];
                let indexed: usize = tiles.values().map(|(mesh, _)| mesh.vertices.len()).sum();
                assert_eq!(entries[1], tiles.values().map(|(mesh, _)| mesh.indices.len()).sum::<usize>());
                let observed = (entries, indexed, tiles.len());
                assert_eq!(*counts.get_or_insert(observed), observed);
            }
            let (entries, indexed, tiles) = counts.unwrap();
            for row in &mut samples { row.sort_unstable(); }
            let capacity_mib = entries.map(|n| n.next_power_of_two() * 104 >> 20);
            eprintln!("{name}: sync full/tiled {samples:?}; GPUI entries {entries:?}; tiled indexed vertices {indexed}; occupied tiles {tiles}; rounded batch MiB {capacity_mib:?}");
        }
    }

    // Baseline for handoff: tiles speed up the active mark, but history still
    // expects whole paths. Measure the cost of converting on release before
    // choosing how to store completed tiled strokes.
    #[derive(Default)]
    struct WholePathHistory {
        completed: super::super::super::StrokePaths,
        active: ActiveTiles,
    }

    impl WholePathHistory {
        fn sync(&mut self, drawing: &Drawing, marks: &[Mark], view: Viewport) -> usize {
            let end = marks.len() - usize::from(drawing.has_gesture());
            let reused = self.completed.sync(&marks[..end], view.0, view.1);
            self.active.sync(drawing, view).expect("fixtures must fit the tile budget");
            reused
        }
    }

    #[test]
    #[ignore = "CPU-only timing of tiled active stroke and whole-path history"]
    fn compare_active_tile_handoff_to_whole_path_history() {
        use super::super::{gpui_path_vertex_count, long_stroke_fixtures};
        use super::super::super::{StrokePaths, coarse_stroke_comparison};
        assert!(!coarse_stroke_comparison());
        let view = (point(px(0.), px(0.)), 1.);
        let style = fixture_style();
        for (name, points) in long_stroke_fixtures() {
            let mut drag_samples = [[Duration::ZERO; 3]; 2];
            let mut release_samples = [[Duration::ZERO; 3]; 2];
            let end = *points.last().unwrap();
            let endpoint = if name == "spaced" { LyonPoint::new(3840.125, 266.375) }
                else { LyonPoint::new(9.125, 206.375) };
            let key = ((endpoint.x.floor() as i32).div_euclid(TILE), (endpoint.y.floor() as i32).div_euclid(TILE));
            let mut counts = None;
            for repeat in 0..3 {
                let mut drawing = Drawing::default();
                let history = Point { x: 20, y: 450 };
                assert!(drawing.begin(Button::Primary, Tool::Freehand, Style::default(), history));
                assert_eq!(drawing.release(Button::Primary, Point { x: 220, y: 450 }), Some(true));
                assert!(drawing.begin(Button::Primary, Tool::Freehand, style, points[0]));
                for &p in &points[1..points.len() - 1] { assert!(drawing.drag(p)); }
                let marks = |d: &Drawing| d.marks().cloned().collect::<Vec<_>>();
                let mut full = StrokePaths::default();
                let mut tiled = WholePathHistory::default();
                let prefix = marks(&drawing);
                full.sync(&prefix, view.0, view.1);
                tiled.sync(&drawing, &prefix, view);
                assert_eq!(tiled.completed.paths.len(), 1);
                let history_path = format!("{:?}", tiled.completed.paths[0].1[0].0);
                assert_eq!(tiled.active.tiles.get(&key).map_or(0, |(mesh, _)| sweep_sample_hits(mesh, endpoint)), 0);
                assert!(drawing.drag(end));
                let updated = marks(&drawing);
                let order = if repeat == 1 { [1, 0] } else { [0, 1] };
                for mode in order {
                    let start = Instant::now();
                    let reused = if mode == 0 { full.sync(&updated, view.0, view.1) }
                        else { tiled.sync(&drawing, &updated, view) };
                    drag_samples[mode][repeat] = start.elapsed();
                    assert_eq!(reused, 1);
                }
                assert_eq!(sweep_sample_hits(&tiled.active.tiles[&key].0, endpoint), 1);
                let full_entries = gpui_path_vertex_count(&full.paths[1].1[0].0);
                let tile_entries: usize = tiled.active.tiles.values().map(|(mesh, _)| mesh.indices.len()).sum();
                let measured = (full_entries, tile_entries);
                assert_eq!(*counts.get_or_insert(measured), measured);
                assert_eq!(drawing.release(Button::Primary, end), Some(false));
                let released = marks(&drawing);
                assert_eq!(released, updated);
                for mode in order {
                    let start = Instant::now();
                    let reused = if mode == 0 { full.sync(&released, view.0, view.1) }
                        else { tiled.sync(&drawing, &released, view) };
                    release_samples[mode][repeat] = start.elapsed();
                    assert_eq!(reused, if mode == 0 { 2 } else { 1 });
                }
                assert_eq!(tiled.completed.paths.len(), 2);
                assert!(tiled.active.tiles.is_empty());
                assert!(tiled.completed.paths.iter().map(|(mark, _)| mark).eq(&released));
                assert_eq!(format!("{:?}", tiled.completed.paths[1].1[0].0), format!("{:?}", full.paths[1].1[0].0));
                assert!(drawing.undo());
                let undone = marks(&drawing);
                assert_eq!(tiled.sync(&drawing, &undone, view), 1);
                assert_eq!(full.sync(&undone, view.0, view.1), 1);
                assert_eq!(tiled.completed.paths.len(), 1);
                assert!(tiled.active.tiles.is_empty());
                assert_eq!(format!("{:?}", tiled.completed.paths[0].1[0].0), history_path);
            }
            for row in drag_samples.iter_mut().chain(&mut release_samples) { row.sort_unstable(); }
            eprintln!("{name}: full/tiled append {drag_samples:?}, release {release_samples:?}, active entries {:?}", counts.unwrap());
        }
    }

    enum StoredStroke {
        Whole(Vec<super::super::super::PaintedPath>),
        Tiled(ActiveTiles),
    }

    #[derive(Default)]
    struct TileHistory {
        viewport: Option<Viewport>,
        history: Vec<(Mark, StoredStroke)>,
        active: ActiveTiles,
    }

    impl TileHistory {
        fn sync_completed(&mut self, marks: &[Mark], view: Viewport) {
            if self.viewport != Some(view) {
                self.history.clear();
                self.active = ActiveTiles::default();
                self.viewport = Some(view);
            }
            let keep = self.history.iter().zip(marks).take_while(|((old, _), new)| old == *new).count();
            self.history.truncate(keep);
            self.history.extend(marks[keep..].iter().map(|mark| {
                (mark.clone(), StoredStroke::Whole(super::super::super::build_paths(mark, view.0, view.1)))
            }));
        }

        fn release(&mut self, drawing: &mut Drawing, button: Button, point: Point, view: Viewport)
            -> Option<(bool, Option<usize>)>
        {
            let changed = drawing.release(button, point)?;
            let completed: Vec<_> = drawing.marks().cloned().collect();
            Some((changed, self.commit(&completed, view)))
        }

        // Also measured directly in the benchmark, which excludes input and
        // construction of the model snapshot from both sides of the timing.
        fn commit(&mut self, completed: &[Mark], view: Viewport) -> Option<usize> {
            let (mark, prefix) = completed.split_last().expect("successful release must publish a mark");
            self.sync_completed(prefix, view);
            let can_transfer = self.active.snapshot.as_ref().is_some_and(|(old_view, style, old)| {
                *old_view == view && *style == mark.style
                    && matches!(&mark.geometry, Geometry::Stroke(points) if points.starts_with(old))
            });
            let mut active = std::mem::take(&mut self.active);
            let mut rebuilt = None;
            let stored = if can_transfer {
                match active.sync_mark(Some(mark), view) {
                    Ok(dirty) if !active.tiles.is_empty() => {
                        rebuilt = Some(dirty.len());
                        StoredStroke::Tiled(active)
                    }
                    _ => StoredStroke::Whole(super::super::super::build_paths(mark, view.0, view.1)),
                }
            } else {
                StoredStroke::Whole(super::super::super::build_paths(mark, view.0, view.1))
            };
            self.history.push((mark.clone(), stored));
            rebuilt
        }
    }

    // Model admission against a single-batch entry budget. These are measured
    // alternate representations, not an estimate of how much a rebuild costs.
    // Return the fewest substitutions, or None if no combination fits.
    fn plan_whole_path_substitutions(
        counts: &[[usize; 2]], // [whole, tiled] per mark in paint order
        limit: u128,
    ) -> Option<(u128, Vec<usize>)> {
        let mut total: u128 = counts.iter().map(|&[_, tiled]| tiled as u128).sum();
        let mut savings: Vec<_> = counts.iter().enumerate().filter_map(|(i, &[whole, tiled])| {
            (tiled > whole).then(|| (tiled - whole, i))
        }).collect();
        // Prefer the newest mark on equal savings; only indices are sorted,
        // never the actual draw order. This minimizes count, not CPU cost.
        savings.sort_unstable_by(|a, b| b.cmp(a));
        let mut whole = Vec::new();
        for (saving, i) in savings {
            if total <= limit { break; }
            total -= saving as u128;
            whole.push(i);
        }
        (total <= limit).then_some((total, whole))
    }

    #[test]
    fn history_budget_distinguishes_admission_replacement_and_no_fit() {
        // Keep the first mark tiled even under pressure: its whole path costs
        // more. Among the other two, one large saving beats two small changes.
        let counts = [[100, 50], [80, 90], [30, 60]];
        assert_eq!(plan_whole_path_substitutions(&counts, 200), Some((200, vec![])));
        assert_eq!(plan_whole_path_substitutions(&counts, 180), Some((170, vec![2])));
        assert_eq!(plan_whole_path_substitutions(&counts, 160), Some((160, vec![2, 1])));
        assert_eq!(plan_whole_path_substitutions(&counts, 159), None);
        assert_eq!(plan_whole_path_substitutions(&[[101, 110]], 100), None);
    }

    struct PreparedWholePath {
        mark: Mark,
        view: Viewport,
        paths: Vec<super::super::super::PaintedPath>,
    }

    impl PreparedWholePath {
        fn build(mark: &Mark, view: Viewport) -> Self {
            Self { mark: mark.clone(), view, paths: super::super::super::build_paths(mark, view.0, view.1) }
        }

        fn take_if_current(self, mark: &Mark, view: Viewport) -> Option<Vec<super::super::super::PaintedPath>> {
            (self.view == view && self.mark == *mark).then_some(self.paths)
        }
    }

    fn whole_path_for_substitution(
        prepared: Option<PreparedWholePath>, mark: &Mark, view: Viewport,
    ) -> Vec<super::super::super::PaintedPath> {
        prepared.and_then(|p| p.take_if_current(mark, view))
            .unwrap_or_else(|| super::super::super::build_paths(mark, view.0, view.1))
    }

    #[test]
    fn prepared_history_path_rejects_stale_mark_or_viewport() {
        let view = (point(px(0.), px(0.)), 1.);
        let a = Point { x: 20, y: 24 };
        let b = Point { x: 70, y: 24 };
        let c = Point { x: 130, y: 24 };
        let mut drawing = Drawing::default();
        assert!(drawing.begin(Button::Primary, Tool::Freehand, fixture_style(), a));
        assert!(drawing.drag(b));
        let before = drawing.marks().last().unwrap().clone();
        let ready = PreparedWholePath::build(&before, view);
        let address = ready.paths.as_ptr();
        let moved = whole_path_for_substitution(Some(ready), &before, view);
        assert_eq!(moved.len(), 1);
        assert_eq!(moved.as_ptr(), address);
        let baseline = format!("{moved:?}");

        assert_eq!(drawing.release(Button::Primary, c), Some(true));
        let after = drawing.marks().last().unwrap();
        let same_length = Mark { style: before.style, geometry: Geometry::Stroke(vec![a, c]) };
        let mut restyled = before.clone();
        restyled.style.rgb[0] -= 1;
        for (mark, viewport) in [
            (after, view), (&same_length, view), (&restyled, view),
            (&before, (view.0, 2.25)), (&before, (point(px(7.), px(-3.)), view.1)),
        ] {
            assert!(PreparedWholePath::build(&before, view).take_if_current(mark, viewport).is_none());
            let resolved = whole_path_for_substitution(Some(PreparedWholePath::build(&before, view)), mark, viewport);
            let expected = whole_path_for_substitution(None, mark, viewport);
            assert_eq!(resolved.len(), 1);
            assert_eq!(format!("{resolved:?}"), format!("{expected:?}"));
            assert_ne!(format!("{resolved:?}"), baseline);
        }
    }

    #[test]
    #[ignore = "CPU-only timing of history repacking; no window or GPU"]
    fn compare_history_budget_repacking_with_prebuilt_paths() {
        use super::super::{gpui_path_vertex_count, long_stroke_fixtures};
        use super::super::super::coarse_stroke_comparison;
        assert!(!coarse_stroke_comparison());
        let view = (point(px(0.), px(0.)), 1.);
        let [(name, points), _] = long_stroke_fixtures();
        assert_eq!(name, "spaced");
        let end = *points.last().unwrap();
        // Entry counts measured by tiled_history_can_cross_a_batch_capacity_step.
        // The plan uses them in both branches, not a tessellation hidden in it.
        let counts = [[417_120, 480_468]; 5];
        let (expected, plan) = plan_whole_path_substitutions(&counts, 1 << 21).unwrap();
        assert_eq!(plan, [4, 3, 2, 1, 0]);
        let mut up_samples = [[Duration::ZERO; 3]; 2];
        let mut prebuild_samples = [Duration::ZERO; 3];
        for repeat in 0..3 {
            for mode in if repeat == 1 { [1, 0] } else { [0, 1] } {
                let mut drawing = Drawing::default();
                let mut tiled = TileHistory::default();
                tiled.sync_completed(&[], view);
                for i in 0..5 {
                    let mut style = fixture_style();
                    style.rgb[0] = 250 + i;
                    assert!(drawing.begin(Button::Primary, Tool::Freehand, style, points[0]));
                    for &p in &points[1..] { assert!(drawing.drag(p)); }
                    tiled.active.sync(&drawing, view).unwrap();
                    if i < 4 {
                        assert_eq!(tiled.release(&mut drawing, Button::Primary, end, view), Some((false, Some(0))));
                    }
                }
                assert_eq!(tiled.history.len(), 4);
                let marks: Vec<_> = drawing.marks().cloned().collect();
                let mut prepared = Vec::new();
                let mut prepared_allocations = Vec::new();
                if mode == 1 {
                    let start = Instant::now();
                    prepared.extend(marks.iter().map(|mark| Some(PreparedWholePath::build(mark, view))));
                    prebuild_samples[repeat] = start.elapsed();
                    prepared_allocations.extend(prepared.iter().map(|entry| entry.as_ref().unwrap().paths.as_ptr()));
                    assert_eq!(prepared.iter().map(|entry| gpui_path_vertex_count(&entry.as_ref().unwrap().paths[0].0)).sum::<usize>() as u128, expected);
                }
                assert_eq!(drawing.release(Button::Primary, end), Some(false));
                assert!(drawing.marks().eq(&marks));
                let start = Instant::now();
                let rebuilt = tiled.commit(&marks, view);
                for &i in &plan {
                    let entry = if mode == 0 { None } else { prepared[i].take() };
                    let paths = whole_path_for_substitution(entry, &marks[i], view);
                    tiled.history[i].1 = StoredStroke::Whole(paths);
                }
                up_samples[mode][repeat] = start.elapsed();
                assert_eq!(rebuilt, Some(0));
                assert!(tiled.active.tiles.is_empty());
                assert!(tiled.history.iter().map(|(mark, _)| mark).eq(&marks));
                let mut total = 0_u128;
                for (i, (_, stored)) in tiled.history.iter().enumerate() {
                    let StoredStroke::Whole(paths) = stored else { panic!("plan left tiles at {i}") };
                    let [path] = paths.as_slice() else { panic!("expected one complete path at {i}") };
                    assert_eq!(path.1, u32::from_be_bytes([250 + i as u8, 255, 255, 107]));
                    if mode == 1 { assert_eq!(paths.as_ptr(), prepared_allocations[i]); }
                    let entries = gpui_path_vertex_count(&path.0);
                    assert_eq!(entries, counts[i][0]);
                    total += entries as u128;
                }
                assert_eq!(total, expected);
            }
        }
        for row in &mut up_samples { row.sort_unstable(); }
        prebuild_samples.sort_unstable();
        eprintln!("spaced 4+1: Up build/move={up_samples:?}; ahead-of-Up build={prebuild_samples:?}; final entries={expected}; both representations before conversion={}", expected + 5 * counts[0][1] as u128);
    }

    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    enum BatchKind { Quad, Path }

    // Narrow CPU model of GPUI 0.2.2's BoundsTree and BatchIterator for
    // already clipped, nonempty primitive bounds without an explicit layer.
    // This does not access GPUI's private Scene or execute its renderer.
    fn modeled_path_batches(items: &[(Bounds<Pixels>, BatchKind, usize)]) -> Vec<usize> {
        let mut ordered: Vec<(Bounds<Pixels>, u32, BatchKind, usize)> = Vec::new();
        for &(bounds, kind, entries) in items {
            let order = 1 + ordered.iter().filter(|(prior, ..)| prior.intersects(&bounds))
                .map(|(_, order, ..)| *order).max().unwrap_or(0);
            ordered.push((bounds, order, kind, entries));
        }
        ordered.sort_by_key(|&(_, order, kind, _)| (order, kind));
        let mut batches = Vec::new();
        let mut path_entries = 0;
        for (_, _, kind, entries) in ordered {
            if kind == BatchKind::Path {
                path_entries += entries;
            } else if path_entries != 0 {
                batches.push(std::mem::take(&mut path_entries));
            }
        }
        if path_entries != 0 { batches.push(path_entries); }
        batches
    }

    #[test]
    fn path_batch_model_distinguishes_clip_adjacency_and_interleaved_quad() {
        use BatchKind::{Path, Quad};
        let bounds = |x: f32, width: f32| Bounds { origin: point(px(x), px(0.)), size: size(px(width), px(64.)) };
        let left = bounds(0., 64.);
        let right = bounds(64., 64.);
        let across = bounds(32., 64.);
        let a = (left, Path, 300);
        let b = (right, Path, 600);
        let overlap = (left, Path, 900);
        assert_eq!(modeled_path_batches(&[a, b, overlap]), [1800]);
        // Although submitted between paths, a quad touching only the boundary
        // sorts before them (same order, Quad < Path), so does not split them.
        assert_eq!(modeled_path_batches(&[a, (right, Quad, 0), overlap]), [1200]);
        // The intersecting quad is ordered after the first pair and before
        // the second pair; no change to the total number of vertices.
        assert_eq!(modeled_path_batches(&[a, b, (across, Quad, 0), a, b]), [900, 900]);
    }

    #[test]
    #[ignore = "CPU-only accounting of retained paths; no GPU allocation or GUI"]
    fn tiled_history_can_cross_a_batch_capacity_step() {
        use super::super::{gpui_path_vertex_count, long_stroke_fixtures};
        use super::super::super::{StrokePaths, coarse_stroke_comparison};
        assert!(!coarse_stroke_comparison());
        let view = (point(px(0.), px(0.)), 1.);
        let [(name, points), _] = long_stroke_fixtures();
        assert_eq!(name, "spaced");
        let mut drawing = Drawing::default();
        let mut full = StrokePaths::default();
        let mut tiled = TileHistory::default();
        tiled.sync_completed(&[], view);
        let mut counts = Vec::new();
        // Model a canvas containing the fixture in full. Insert a background
        // quad before the paths, never between marks in the regular case.
        let canvas = Bounds { origin: view.0, size: size(px(7680.), px(4320.)) };
        let quad = (canvas, BatchKind::Quad, 0);
        let mut tile_items = vec![quad];
        let mut split = 0;
        let capacity = |[a, b]: [usize; 2]| [a, b].map(|n| n.next_power_of_two() * 104 >> 20);
        let mut total = [0; 2];
        for i in 0..5 {
            // Separate marks on the same trajectory; distinct colors also
            // distinguish mark order. The one-batch estimate is conditional.
            let mut style = fixture_style();
            style.rgb[0] = 250 + i as u8;
            assert!(drawing.begin(Button::Primary, Tool::Freehand, style, points[0]));
            for &p in &points[1..] { assert!(drawing.drag(p)); }
            tiled.active.sync(&drawing, view).unwrap();
            assert_eq!(tiled.release(&mut drawing, Button::Primary, *points.last().unwrap(), view), Some((false, Some(0))));
            let marks: Vec<_> = drawing.marks().cloned().collect();
            assert_eq!(full.sync(&marks, view.0, view.1), i);
            assert_eq!(full.paths.len(), i + 1);
            assert!(tiled.history.iter().map(|(m, _)| m).eq(&marks));
            assert!(tiled.active.tiles.is_empty());
            let StoredStroke::Tiled(saved) = &tiled.history[i].1 else { panic!("expected transferred geometry") };
            let entries: usize = saved.tiles.values().map(|(_, path)| gpui_path_vertex_count(path)).sum();
            assert_eq!(entries, saved.tiles.values().map(|(mesh, _)| mesh.indices.len()).sum::<usize>());
            if i == 3 { split = tile_items.len(); }
            for (&key, (mesh, _)) in &saved.tiles {
                // Reconstruct Path bounds from its starting vertex and indexed
                // vertices, then apply the same tile and canvas clip at scale 1.
                let first = mesh.vertices[0];
                let (mut min, mut max) = (first, first);
                for &index in &mesh.indices {
                    let p = mesh.vertices[index as usize];
                    min.x = min.x.min(p.x);
                    min.y = min.y.min(p.y);
                    max.x = max.x.max(p.x);
                    max.y = max.y.max(p.y);
                }
                let clipped = Bounds::from_corners(min.into(), max.into())
                    .intersect(&tile(key).bounds(view.0, view.1)).intersect(&canvas);
                if !clipped.is_empty() {
                    tile_items.push((clipped, BatchKind::Path, mesh.indices.len()));
                }
            }
            let [whole] = full.paths[i].1.as_slice() else { panic!("expected one full path") };
            let added = [gpui_path_vertex_count(&whole.0), entries];
            counts.push(added);
            for (total, added) in total.iter_mut().zip(added) { *total += added; }
            eprintln!("completed={}: GPUI entries={total:?}; one-batch MiB={:?}", i + 1, capacity(total));
            let [stock, tiled_mib] = capacity(total);
            if i < 4 { assert_eq!(stock, tiled_mib); }
            else { assert_eq!(tiled_mib, stock * 2); }
        }
        assert_eq!(capacity(total), [208, 416]);
        let limit = 1_u128 << 21;
        assert_eq!(plan_whole_path_substitutions(&counts[..4], limit), Some((1_921_872, vec![])));
        assert_eq!(plan_whole_path_substitutions(&counts, limit), Some((2_085_600, vec![4, 3, 2, 1, 0])));
        // Sixth identical mark cannot fit even if every path is whole.
        let mut six = counts.clone();
        six.push(counts[0]);
        assert_eq!(plan_whole_path_substitutions(&six, limit), None);
        let regular = modeled_path_batches(&tile_items);
        assert_eq!(regular, [total[1]]);
        // A full-canvas quad inserted after the third mark overlaps the
        // preceding and following paths, so it becomes a real separator.
        tile_items.insert(split, quad);
        let separated = modeled_path_batches(&tile_items);
        let first_three: usize = counts[..3].iter().map(|n| n[1]).sum();
        assert_eq!(separated, [first_three, total[1] - first_three]);
        let peak_mib = |batches: &[usize]| batches.iter().max().unwrap().next_power_of_two() * 104 >> 20;
        assert_eq!([peak_mib(&regular), peak_mib(&separated)], [416, 208]);
        eprintln!("modeled path batches regular={regular:?}; with interleaved quad={separated:?}");
        assert!(drawing.undo());
        let marks: Vec<_> = drawing.marks().cloned().collect();
        full.sync(&marks, view.0, view.1);
        tiled.sync_completed(&marks, view);
        assert_eq!(full.paths.len(), 4);
        assert!(tiled.history.iter().map(|(m, _)| m).eq(&marks));
        let after_undo = [
            full.paths.iter().flat_map(|(_, paths)| paths).map(|(path, _)| gpui_path_vertex_count(path)).sum(),
            tiled.history.iter().map(|(_, stored)| match stored {
                StoredStroke::Tiled(saved) => saved.tiles.values().map(|(mesh, _)| mesh.indices.len()).sum::<usize>(),
                StoredStroke::Whole(_) => panic!("undo discarded tiled prefix"),
            }).sum(),
        ];
        let removed = counts.pop().unwrap();
        assert_eq!(after_undo, [total[0] - removed[0], total[1] - removed[1]]);
        eprintln!("after undo: GPUI entries={after_undo:?}; one-batch MiB={:?}", capacity(after_undo));
        // Required capacity for a fresh buffer, not a claim that GPUI shrinks.
        assert_eq!(capacity(after_undo), [208, 208]);
    }

    #[test]
    fn tile_history_rejects_foreign_and_repeated_release() {
        let view = (point(px(0.), px(0.)), 1.);
        let a = Point { x: 20, y: 24 };
        let b = Point { x: 90, y: 24 };
        let foreign = Point { x: 130, y: 24 };
        let mut drawing = Drawing::default();
        assert!(drawing.begin(Button::Primary, Tool::Freehand, Style::default(), a));
        assert_eq!(drawing.release(Button::Primary, b), Some(true));
        let mut tiled = TileHistory::default();
        let history: Vec<_> = drawing.marks().cloned().collect();
        tiled.sync_completed(&history, view);
        assert!(drawing.begin(Button::Primary, Tool::Freehand, fixture_style(), a));
        assert!(drawing.drag(b));
        tiled.active.sync(&drawing, view).unwrap();
        let before = tiled.active.snapshot.clone();
        let key = (0, 0);
        let indices = tiled.active.tiles[&key].0.indices.as_ptr();
        assert_eq!(tiled.release(&mut drawing, Button::Secondary, foreign, view), None);
        assert!(drawing.has_gesture());
        assert!(matches!(&drawing.marks().last().unwrap().geometry, Geometry::Stroke(points) if points == &[a, b]));
        assert_eq!(tiled.active.snapshot, before);
        assert_eq!(tiled.active.tiles[&key].0.indices.as_ptr(), indices);
        assert!(tiled.history.iter().map(|(mark, _)| mark).eq(&history));

        assert_eq!(tiled.release(&mut drawing, Button::Primary, b, view), Some((false, Some(0))));
        assert!(!drawing.has_gesture());
        assert!(tiled.active.tiles.is_empty());
        assert_eq!(tiled.release(&mut drawing, Button::Primary, foreign, view), None);
        assert_eq!(tiled.history.len(), 2);
        assert!(tiled.history.iter().map(|(mark, _)| mark).eq(drawing.marks()));
        let StoredStroke::Tiled(saved) = &tiled.history[1].1 else { panic!("missing transferred stroke") };
        assert_eq!(saved.tiles[&key].0.indices.as_ptr(), indices);
    }

    #[test]
    fn tile_history_uses_whole_path_when_release_exceeds_tile_budget() {
        use super::super::super::build_paths;
        let view = (point(px(0.), px(0.)), 1.);
        let a = Point { x: 20, y: 24 };
        let b = Point { x: 90, y: 24 };
        // In-range coordinates, but the release segment crosses >4096 tiles.
        let up = Point { x: 300_000, y: 24 };
        let mut drawing = Drawing::default();
        let mut tiled = TileHistory::default();
        assert!(drawing.begin(Button::Primary, Tool::Freehand, Style::default(), a));
        assert_eq!(drawing.release(Button::Primary, b), Some(true));
        let original = drawing.marks().next().unwrap().clone();
        tiled.sync_completed(std::slice::from_ref(&original), view);
        let StoredStroke::Whole(history) = &tiled.history[0].1 else { panic!("expected whole history") };
        let history_allocation = history.as_ptr();

        assert!(drawing.begin(Button::Primary, Tool::Freehand, fixture_style(), a));
        assert!(drawing.drag(b));
        tiled.active.sync(&drawing, view).unwrap();
        assert!(!tiled.active.tiles.is_empty());
        assert_eq!(tiled.active.plan_dirty(&[b, up]), Err(UseFullStroke::TileBudget));
        let prefix = drawing.marks().last().unwrap().clone();
        assert_eq!(tiled.release(&mut drawing, Button::Primary, up, view), Some((true, None)));
        assert!(!drawing.has_gesture());
        assert!(tiled.active.snapshot.is_none() && tiled.active.tiles.is_empty());
        assert_eq!(tiled.history.len(), 2);
        assert!(tiled.history.iter().map(|(mark, _)| mark).eq(drawing.marks()));
        let (mark, stored) = &tiled.history[1];
        assert!(matches!(&mark.geometry, Geometry::Stroke(points) if points == &[a, b, up]));
        let StoredStroke::Whole(path) = stored else { panic!("partial tiles escaped into history") };
        assert_eq!(path.len(), 1);
        let expected = build_paths(mark, view.0, view.1);
        assert_eq!(format!("{path:?}"), format!("{expected:?}"));
        assert_ne!(format!("{path:?}"), format!("{:?}", build_paths(&prefix, view.0, view.1)));
        assert!(drawing.undo());
        tiled.sync_completed(&drawing.marks().cloned().collect::<Vec<_>>(), view);
        assert_eq!(tiled.history.len(), 1);
        assert_eq!(tiled.history[0].0, original);
        assert!(matches!(&tiled.history[0].1, StoredStroke::Whole(paths) if paths.as_ptr() == history_allocation));
    }

    #[test]
    #[ignore = "CPU-only timing of the tile budget fallback on release"]
    fn compare_active_tile_budget_fallback_on_release() {
        use super::super::{gpui_path_vertex_count, long_stroke_fixtures};
        use super::super::super::{StrokePaths, coarse_stroke_comparison};
        use std::fmt::Write;
        use std::hash::{DefaultHasher, Hasher};

        // GPUI 0.2.2 keeps path vertices private; stream Debug without holding
        // two dense dumps in memory. Compare both paths on the same candidate.
        #[derive(Default)]
        struct PathDigest(DefaultHasher);
        impl std::fmt::Write for PathDigest {
            fn write_str(&mut self, fragment: &str) -> std::fmt::Result {
                self.0.write(fragment.as_bytes());
                Ok(())
            }
        }
        let digest = |path: &super::super::super::PaintedPath| {
            let mut out = PathDigest::default();
            write!(&mut out, "{path:?}").unwrap();
            out.0.finish()
        };

        assert!(!coarse_stroke_comparison());
        let view = (point(px(0.), px(0.)), 1.);
        for (name, points) in long_stroke_fixtures() {
            assert_eq!(points.len(), 2048);
            let last = points[2046];
            let up = Point { x: 300_000, y: last.y };
            assert!(i64::from(up.x) <= MAX_COORD);
            let pending = [last, up];
            let corridor = Corridor::new(last, up).keys().count();
            assert!(corridor > MAX_TILES && corridor < MAX_CANDIDATES);
            let mut samples = [[Duration::ZERO; 3]; 2];
            let mut entries = 0;
            for repeat in 0..3 {
                let mut drawing = Drawing::default();
                let marks = |d: &Drawing| d.marks().cloned().collect::<Vec<_>>();
                assert!(drawing.begin(Button::Primary, Tool::Freehand, Style::default(), Point { x: 20, y: 450 }));
                assert_eq!(drawing.release(Button::Primary, Point { x: 220, y: 450 }), Some(true));
                assert!(drawing.begin(Button::Primary, Tool::Freehand, fixture_style(), points[0]));
                for &p in &points[1..2047] { assert!(drawing.drag(p)); }
                let before = marks(&drawing);
                let mut full = StrokePaths::default();
                full.sync(&before, view.0, view.1);
                let mut tiled = TileHistory::default();
                tiled.sync_completed(&before[..1], view);
                tiled.active.sync(&drawing, view).unwrap();
                assert!(!tiled.active.tiles.is_empty());
                assert_eq!(tiled.active.plan_dirty(&pending), Err(UseFullStroke::TileBudget));
                assert_eq!(drawing.release(Button::Primary, up), Some(true));
                let after = marks(&drawing);
                for mode in if repeat == 1 { [1, 0] } else { [0, 1] } {
                    let start = Instant::now();
                    if mode == 0 {
                        let reused = full.sync(&after, view.0, view.1);
                        samples[0][repeat] = start.elapsed();
                        assert_eq!(reused, 1);
                    } else {
                        let result = tiled.commit(&after, view);
                        samples[1][repeat] = start.elapsed();
                        assert_eq!(result, None);
                    }
                }
                assert!(tiled.active.tiles.is_empty() && tiled.active.snapshot.is_none());
                assert!(tiled.history.iter().map(|(m, _)| m).eq(&after));
                let StoredStroke::Whole(saved) = &tiled.history[1].1 else { panic!("expected fallback") };
                let [saved] = saved.as_slice() else { panic!("expected one fallback path") };
                let [base] = full.paths[1].1.as_slice() else { panic!("expected one full path") };
                if repeat == 2 {
                    assert_eq!(digest(saved), digest(base));
                    entries = gpui_path_vertex_count(&saved.0);
                    assert_eq!(entries, gpui_path_vertex_count(&base.0));
                    let Geometry::Stroke(points) = &after[1].geometry else { unreachable!() };
                    assert_eq!(points.last(), Some(&up));
                    let path = stroke_union_contour(points.iter().copied(), points.windows(2).map(|p| (p[0], p[1])),
                        12., |x, y| point(px(x), px(y))).build();
                    let mesh = tessellate_stroke_union(&path, &FillOptions::non_zero()).unwrap();
                    assert_eq!(mesh.indices.len(), entries);
                    assert_eq!(sweep_sample_hits(&mesh, LyonPoint::new(up.x as f32 + 4.125, up.y as f32 + 0.375)), 1);
                }
            }
            for row in &mut samples { row.sort_unstable(); }
            let mib = entries.next_power_of_two() * 104 >> 20;
            eprintln!("{name}: fallback on Up, full/tiled {samples:?}; corridor={corridor}; GPUI entries={entries}; one batch MiB={mib}");
        }
    }

    #[test]
    fn tile_history_does_not_transfer_cancelled_or_stale_viewport_geometry() {
        let view = (point(px(0.), px(0.)), 1.);
        let shifted = (point(px(7.), px(-3.)), 2.25);
        let a = Point { x: 20, y: 24 };
        let b = Point { x: 90, y: 24 };
        let marks = |d: &Drawing| d.marks().cloned().collect::<Vec<_>>();
        let mut drawing = Drawing::default();
        assert!(drawing.begin(Button::Primary, Tool::Freehand, Style::default(), a));
        assert_eq!(drawing.release(Button::Primary, b), Some(true));
        let original = marks(&drawing);
        let mut tiled = TileHistory::default();
        tiled.sync_completed(&original, view);

        assert!(drawing.begin(Button::Primary, Tool::Freehand, fixture_style(), a));
        assert!(drawing.drag(b));
        assert!(!tiled.active.sync(&drawing, view).unwrap().is_empty());
        assert!(drawing.undo());
        tiled.sync_completed(&marks(&drawing), view);
        assert!(tiled.active.sync(&drawing, view).unwrap().is_empty());
        assert!(tiled.active.tiles.is_empty());
        assert!(tiled.history.iter().map(|(mark, _)| mark).eq(&original));

        assert!(drawing.begin(Button::Primary, Tool::Freehand, fixture_style(), a));
        assert!(drawing.drag(b));
        tiled.active.sync(&drawing, view).unwrap();
        assert_eq!(drawing.release(Button::Primary, b), Some(false));
        let completed = marks(&drawing);
        assert_eq!(tiled.commit(&completed, shifted), None);
        assert!(tiled.active.tiles.is_empty());
        assert!(tiled.history.iter().map(|(mark, _)| mark).eq(&completed));
        let StoredStroke::Whole(paths) = &tiled.history[1].1 else { panic!("stale tiles were transferred") };
        let expected = super::super::super::build_paths(&completed[1], shifted.0, shifted.1);
        assert_eq!(paths.len(), 1);
        assert_eq!(format!("{paths:?}"), format!("{expected:?}"));
    }

    #[test]
    #[ignore = "CPU-only benchmark of reusable tiled history, no GUI"]
    fn compare_active_tile_transfer_on_release() {
        use super::super::{gpui_path_vertex_count, long_stroke_fixtures};
        use super::super::super::{StrokePaths, coarse_stroke_comparison};
        assert!(!coarse_stroke_comparison());
        let view = (point(px(0.), px(0.)), 1.);
        for (name, points) in long_stroke_fixtures() {
            let endpoint = if name == "spaced" { LyonPoint::new(3840.125, 266.375) }
                else { LyonPoint::new(9.125, 206.375) };
            let key = ((endpoint.x.floor() as i32).div_euclid(TILE), (endpoint.y.floor() as i32).div_euclid(TILE));
            let tail = Corridor::new(points[2046], points[2047]);
            for new_on_up in [false, true] {
                let mut samples = [[Duration::ZERO; 3]; 2];
                let mut stats = None;
                for repeat in 0..3 {
                    let mut drawing = Drawing::default();
                    let marks = |d: &Drawing| d.marks().cloned().collect::<Vec<_>>();
                    assert!(drawing.begin(Button::Primary, Tool::Freehand, Style::default(), Point { x: 20, y: 450 }));
                    assert_eq!(drawing.release(Button::Primary, Point { x: 220, y: 450 }), Some(true));
                    assert!(drawing.begin(Button::Primary, Tool::Freehand, fixture_style(), points[0]));
                    for &p in &points[1..2048 - usize::from(new_on_up)] { assert!(drawing.drag(p)); }
                    let before = marks(&drawing);
                    let mut full = StrokePaths::default();
                    full.sync(&before, view.0, view.1);
                    let mut tiled = TileHistory::default();
                    tiled.sync_completed(&before[..1], view);
                    tiled.active.sync(&drawing, view).unwrap();
                    assert_eq!(tiled.active.tiles.get(&key).map_or(0, |(mesh, _)| sweep_sample_hits(mesh, endpoint)), usize::from(!new_on_up));
                    // A non-tail tile's nonempty index allocation must survive the move.
                    let (&untouched, (mesh, _)) = tiled.active.tiles.iter().find(|(key, _)| !tail.touches(**key)).unwrap();
                    let allocation = mesh.indices.as_ptr();
                    assert_eq!(drawing.release(Button::Primary, points[2047]), Some(new_on_up));
                    let after = marks(&drawing);
                    for mode in if repeat == 1 { [1, 0] } else { [0, 1] } {
                        let start = Instant::now();
                        if mode == 0 {
                            let reused = full.sync(&after, view.0, view.1);
                            samples[0][repeat] = start.elapsed();
                            assert_eq!(reused, 2 - usize::from(new_on_up));
                        } else {
                            let updated = tiled.commit(&after, view);
                            samples[1][repeat] = start.elapsed();
                            assert_eq!(updated, Some(if new_on_up { tail.keys().count() } else { 0 }));
                        }
                    }
                    assert!(tiled.history.iter().map(|(mark, _)| mark).eq(&after));
                    assert!(tiled.active.snapshot.is_none() && tiled.active.tiles.is_empty());
                    let StoredStroke::Tiled(stored) = &tiled.history[1].1 else { panic!("stroke was not transferred") };
                    assert_eq!(stored.tiles[&untouched].0.indices.as_ptr(), allocation);
                    assert_eq!(sweep_sample_hits(&stored.tiles[&key].0, endpoint), 1);
                    let entries = [gpui_path_vertex_count(&full.paths[1].1[0].0), stored.tiles.values().map(|(m, _)| m.indices.len()).sum()];
                    let observed = (entries, stored.tiles.values().map(|(m, _)| m.vertices.len()).sum::<usize>());
                    assert_eq!(*stats.get_or_insert(observed), observed);
                    assert!(drawing.undo());
                    tiled.sync_completed(&marks(&drawing), view);
                    assert!(tiled.history.iter().map(|(mark, _)| mark).eq(&before[..1]));
                    assert!(matches!(&tiled.history[0].1, StoredStroke::Whole(paths) if !paths.is_empty()));
                }
                for row in &mut samples { row.sort_unstable(); }
                let (entries, indexed) = stats.unwrap();
                let mib = entries.map(|n| n.next_power_of_two() * 104 >> 20);
                eprintln!("{name} new_on_up={new_on_up}: release full/tiled {samples:?}, active mark entries={entries:?}, tiled vertices={indexed}, batch MiB={mib:?}");
            }
        }
    }

    #[test]
    fn culled_active_tile_cache_handles_gesture_and_viewport_changes() {
        let mut drawing = Drawing::default();
        let mut cache = ActiveTiles::default();
        let style = Style { brush: Brush::Marker, width: 8.try_into().unwrap(), ..Style::default() };
        let view = (point(px(0.), px(0.)), 1.);
        let points = [Point { x: 8, y: 24 }, Point { x: 30, y: 24 }, Point { x: 88, y: 24 }, Point { x: 146, y: 24 }];
        assert!(drawing.begin(Button::Primary, Tool::Freehand, style, points[0]));
        assert!(cache.sync(&drawing, view).unwrap().is_empty() && cache.tiles.is_empty());
        assert!(drawing.drag(points[1]));
        cache.sync(&drawing, view).unwrap();
        assert_matches_cold(&cache, &points[..2], view);
        assert!(!cache.tiles.contains_key(&(2, 0)));
        assert!(drawing.drag(points[2]));
        assert!(drawing.drag(points[3])); // two events pending before the next sync
        assert!(cache.sync(&drawing, view).unwrap().contains(&(2, 0)));
        assert_matches_cold(&cache, &points, view);
        let endpoint = LyonPoint::new(146.125, 25.375);
        assert_eq!(sweep_sample_hits(&cache.tiles[&(2, 0)].0, endpoint), 1);
        assert!(cache.sync(&drawing, view).unwrap().is_empty());

        let moved = (point(px(17.), px(-9.)), 2.25);
        assert!(cache.sync(&drawing, moved).unwrap().contains(&(0, 0)));
        assert_matches_cold(&cache, &points, moved);
        // Independent logical sample: do not use the transform in tile_mesh.
        let moved_endpoint = LyonPoint::new(17. + 146.125 / 2.25, -9. + 25.375 / 2.25);
        assert_eq!(sweep_sample_hits(&cache.tiles[&(2, 0)].0, moved_endpoint), 1);
        let translated = (point(px(-8.), px(11.)), 2.25);
        assert!(cache.sync(&drawing, translated).unwrap().contains(&(0, 0)));
        assert_matches_cold(&cache, &points, translated);

        assert!(drawing.undo());
        assert!(cache.sync(&drawing, translated).unwrap().is_empty() && cache.tiles.is_empty());
        let replacement = [Point { x: -92, y: 23 }, Point { x: -61, y: 24 }];
        assert!(drawing.begin(Button::Primary, Tool::Freehand, style, replacement[0]));
        assert!(drawing.drag(replacement[1]));
        cache.sync(&drawing, translated).unwrap();
        assert_matches_cold(&cache, &replacement, translated);
        let pending = Point { x: -31, y: 27 };
        let up = Point { x: 9, y: 30 };
        assert!(drawing.drag(pending));
        assert_eq!(drawing.release(Button::Primary, up), Some(true)); // no sync between drag and release
        assert!(cache.sync(&drawing, translated).unwrap().is_empty() && cache.tiles.is_empty());
        let finished = Mark {
            style, geometry: Geometry::Stroke(vec![replacement[0], replacement[1], pending, up]),
        };
        assert!(drawing.marks().eq([&finished]));
        // Finished history stays on the existing renderer and must include Up(C).
        let mut history = super::super::super::StrokePaths::default();
        let old = Mark { style, geometry: Geometry::Stroke(vec![replacement[0], replacement[1], pending]) };
        history.sync(&[old], translated.0, translated.1);
        assert_eq!(history.paths[0].1.len(), 1);
        let without_up = format!("{:?}", history.paths[0].1[0].0);
        let actual: Vec<_> = drawing.marks().cloned().collect();
        assert_eq!(history.sync(&actual, translated.0, translated.1), 0);
        assert_eq!(history.paths[0].1.len(), 1);
        assert_ne!(format!("{:?}", history.paths[0].1[0].0), without_up);
        assert!(drawing.undo());
        assert!(drawing.redo_completed());
        assert!(drawing.marks().eq([&finished]));
        assert!(cache.sync(&drawing, translated).unwrap().is_empty() && cache.tiles.is_empty());
    }
}

type Vertex = [f32; 2];

fn clip_tile_mesh(
    mesh: lyon_tessellation::VertexBuffers<lyon_tessellation::math::Point, u32>,
    region: &Region,
) -> lyon_tessellation::VertexBuffers<lyon_tessellation::math::Point, u32> {
    trim_tile_mesh(mesh, region, false)
}

fn trim_tile_mesh(
    mesh: lyon_tessellation::VertexBuffers<lyon_tessellation::math::Point, u32>,
    region: &Region,
    retain_crossing: bool,
) -> lyon_tessellation::VertexBuffers<lyon_tessellation::math::Point, u32> {
    let bounds = [region.x as f32, (region.x + region.width) as f32,
        region.y as f32, (region.y + region.height) as f32];
    trim_mesh(mesh, bounds, (!retain_crossing).then_some(region))
}

fn trim_mesh(
    mesh: lyon_tessellation::VertexBuffers<lyon_tessellation::math::Point, u32>,
    [left, right, top, bottom]: [f32; 4],
    clip_region: Option<&Region>,
) -> lyon_tessellation::VertexBuffers<lyon_tessellation::math::Point, u32> {
    use lyon_tessellation::{VertexBuffers, math::Point as LyonPoint};
    let mut clipped = VertexBuffers::new();
    let mut input_remap = vec![None; mesh.vertices.len()];
    for tri in mesh.indices.chunks_exact(3) {
        let ids = [tri[0], tri[1], tri[2]].map(|i| i as usize);
        let vertices = ids.map(|i| mesh.vertices[i]);
        if vertices.iter().all(|p| p.x < left) || vertices.iter().all(|p| p.x > right)
            || vertices.iter().all(|p| p.y < top) || vertices.iter().all(|p| p.y > bottom)
        {
            continue;
        }
        if clip_region.is_none() || vertices.iter().all(|p| (left..=right).contains(&p.x) && (top..=bottom).contains(&p.y)) {
            for (id, vertex) in ids.into_iter().zip(vertices) {
                let index = *input_remap[id].get_or_insert_with(|| {
                    let index = u32::try_from(clipped.vertices.len()).unwrap();
                    clipped.vertices.push(vertex);
                    index
                });
                clipped.indices.push(index);
            }
            continue;
        }
        let polygon = clip_polygon_with_pad(vertices.map(|p| [p.x, p.y]).to_vec(), clip_region.unwrap(), 0.);
        let base = u32::try_from(clipped.vertices.len()).unwrap();
        let mut used = false;
        for i in 1..polygon.len().saturating_sub(1) {
            let [a, b, c] = [polygon[0], polygon[i], polygon[i + 1]].map(|[x, y]| LyonPoint::new(x, y));
            if (b - a).cross(c - a) != 0. {
                clipped.indices.extend([base, base + i as u32, base + i as u32 + 1]);
                used = true;
            }
        }
        if used {
            clipped.vertices.extend(polygon.into_iter().map(|[x, y]| LyonPoint::new(x, y)));
        }
    }
    clipped
}

#[test]
fn clip_tile_mesh_removes_coverage_beyond_tile_edge() {
    use super::sweep_sample_hits;
    use lyon_tessellation::{VertexBuffers, math::Point as LyonPoint};
    let p = LyonPoint::new;
    let region = Region { x: 0, y: 0, width: 8, height: 8 };
    let mesh = VertexBuffers {
        vertices: vec![p(2., 2.), p(14., 2.), p(2., 14.)],
        indices: vec![0, 1, 2],
    };
    let inside = p(4.125, 3.25);
    let outside = p(9.125, 3.25);
    assert_eq!(sweep_sample_hits(&mesh, inside), 1);
    assert_eq!(sweep_sample_hits(&mesh, outside), 1);
    let clipped = clip_tile_mesh(mesh, &region);
    assert_eq!(sweep_sample_hits(&clipped, inside), 1);
    assert_eq!(sweep_sample_hits(&clipped, outside), 0);
    assert!(clipped.vertices.iter().all(|p| (0. ..=8.).contains(&p.x) && (0. ..=8.).contains(&p.y)));
}

#[test]
fn tile_culling_retains_crossing_triangle_without_splitting() {
    use lyon_tessellation::{VertexBuffers, math::Point as LyonPoint};
    let p = LyonPoint::new;
    let tile = Region { x: 0, y: 0, width: 8, height: 8 };
    let crossing = [p(2., 2.), p(14., 2.), p(2., 14.)];
    let mut vertices = crossing.to_vec();
    vertices.extend([p(10., 1.), p(11., 1.), p(10., 2.)]);
    let mesh = VertexBuffers { vertices, indices: vec![0, 1, 2, 3, 4, 5] };
    let culled = trim_tile_mesh(mesh, &tile, true);
    assert_eq!(culled.indices, [0, 1, 2]);
    assert_eq!(culled.vertices, crossing);
}

// The older pre-tessellation experiment expands by a pixel beyond its final mask.
fn clip_polygon(polygon: Vec<Vertex>, region: &Region) -> Vec<Vertex> {
    clip_polygon_with_pad(polygon, region, 1.)
}

fn clip_polygon_with_pad(mut polygon: Vec<Vertex>, region: &Region, pad: f32) -> Vec<Vertex> {
    for (axis, limit, keep_greater) in [
        (0, region.x as f32 - pad, true),
        (0, (region.x + region.width) as f32 + pad, false),
        (1, region.y as f32 - pad, true),
        (1, (region.y + region.height) as f32 + pad, false),
    ] {
        let Some(mut prev) = polygon.last().copied() else {
            break;
        };
        let inside = |p: Vertex| {
            if keep_greater {
                p[axis] >= limit
            } else {
                p[axis] <= limit
            }
        };
        let mut out = Vec::new();
        for curr in polygon {
            if inside(prev) != inside(curr) {
                let t = (limit - prev[axis]) / (curr[axis] - prev[axis]);
                let mut cross = prev;
                cross[axis] = limit;
                cross[1 - axis] += t * (curr[1 - axis] - prev[1 - axis]);
                out.push(cross);
            }
            if inside(curr) {
                out.push(curr);
            }
            prev = curr;
        }
        polygon = out;
    }
    polygon
}

fn build_polygon_partition(
    points: &[Point],
    regions: impl IntoIterator<Item = Region>,
    origin: gpui::Point<Pixels>,
    scale: f32,
    clip: bool,
) -> Result<Vec<(Bounds<Pixels>, Path<Pixels>)>, String> {
    // Approximation deliberately test-only: using a polygon is not equivalent
    // to lyon's flattening of the original cubic, even far from the seam.
    let radius = f32::from(STRESS_WIDTH) * scale / 2.;
    let pad = radius.ceil() as i32 + 1;
    let circle: [Vertex; 32] = std::array::from_fn(|i| {
        let angle = (i as f32) * std::f32::consts::TAU / 32.;
        let (sin, cos) = angle.sin_cos();
        [radius * cos, -radius * sin]
    });
    let physical = |p: Point| [p.x as f32, p.y as f32];
    regions
        .into_iter()
        .filter_map(|region| {
            let mut builder =
                PathBuilder::fill().with_style(PathStyle::Fill(FillOptions::non_zero()));
            let mut nonempty = false;
            let mut append = |outline| {
                let polygon = if clip {
                    clip_polygon(outline, &region)
                } else {
                    outline
                };
                if polygon.len() >= 3 {
                    let pos = |[x, y]: Vertex| origin + point(px(x / scale), px(y / scale));
                    builder.move_to(pos(polygon[0]));
                    for &v in &polygon[1..] {
                        builder.line_to(pos(v));
                    }
                    builder.close();
                    nonempty = true;
                }
            };
            for &p in points.iter().filter(|&&p| region.intersects(p, p, pad)) {
                let [x, y] = physical(p);
                append(circle.iter().map(|[dx, dy]| [x + dx, y + dy]).collect());
            }
            for pair in points
                .windows(2)
                .filter(|p| region.intersects(p[0], p[1], pad))
            {
                let [ax, ay] = physical(pair[0]);
                let [bx, by] = physical(pair[1]);
                let (dx, dy) = (bx - ax, by - ay);
                let len = dx.hypot(dy);
                if len == 0. {
                    continue;
                }
                let (nx, ny) = (-dy * radius / len, dx * radius / len);
                append(vec![
                    [ax + nx, ay + ny],
                    [bx + nx, by + ny],
                    [bx - nx, by - ny],
                    [ax - nx, ay - ny],
                ]);
            }
            nonempty.then(|| {
                builder
                    .build()
                    .map(|path| (region.bounds(origin, scale), path))
                    .map_err(|error| error.to_string())
            })
        })
        .collect()
}

#[test]
fn convex_clip_preserves_covering_rectangle_and_rejects_outside_polygon() {
    let region = Region {
        x: 10,
        y: 20,
        width: 15,
        height: 12,
    };
    let full = clip_polygon(vec![[0., 0.], [50., 0.], [50., 50.], [0., 50.]], &region);
    assert_eq!(full.len(), 4);
    for corner in [[9., 19.], [26., 19.], [26., 33.], [9., 33.]] {
        assert!(full.contains(&corner));
    }
    assert!(clip_polygon(vec![[0., 0.], [5., 0.], [5., 5.]], &region).is_empty());
}

#[test]
#[ignore = "CPU-only overflow reproduction and partition comparison"]
fn partition_gpui_path_limit_large_serpentine() {
    let mut points = Vec::new();
    for row in 0..140 {
        for col in 0..240 {
            let x = if row % 2 == 0 { col } else { 239 - col };
            points.push(Point {
                x: 20 + x * 30,
                y: 20 + row * 30 + (col % 2) * 6,
            });
        }
    }
    let origin = point(px(0.), px(0.));
    for count in [2048, 8192, 32768] {
        let regions = (0..VIEW.1).step_by(SIDE as usize).flat_map(|y| {
            (0..VIEW.0).step_by(SIDE as usize).map(move |x| Region {
                x,
                y,
                width: SIDE.min(VIEW.0 - x),
                height: SIDE.min(VIEW.1 - y),
            })
        });
        let start = Instant::now();
        let paths = build_partition(&points[..count], regions, origin, 1.).unwrap();
        assert!(paths.len() > 2);
        eprintln!(
            "stroke={count} points, prepared={} regions, CPU={:?}",
            paths.len(),
            start.elapsed()
        );
    }
}

#[test]
#[ignore = "CPU-only stress test of a stroke concentrated in one region"]
fn partition_gpui_path_limit_dense_region() {
    // 2048 distinct, tightly spaced samples in a single tile. A narrower mask
    // does not necessarily reduce the number of submitted contours enough.
    let points: Vec<_> = (0..32)
        .flat_map(|y| {
            (0..64).map(move |i| {
                let x = if y % 2 == 0 { i } else { 63 - i };
                Point {
                    x: 20 + 3 * x,
                    y: 20 + 6 * y + (i % 2) * 2,
                }
            })
        })
        .collect();
    let origin = point(px(0.), px(0.));
    for side in [256, 128, 64, 32] {
        for mode in ["cubic", "polygon", "clipped"] {
            let regions = (0..256).step_by(side as usize).flat_map(|y| {
                (0..256).step_by(side as usize).map(move |x| Region {
                    x,
                    y,
                    width: side,
                    height: side,
                })
            });
            let start = Instant::now();
            let result = if mode == "cubic" {
                build_partition(&points, regions, origin, 1.)
            } else {
                build_polygon_partition(&points, regions, origin, 1., mode == "clipped")
            };
            match result {
                Ok(paths) => eprintln!(
                    "dense {mode} side={side}, built {} paths in {:?}",
                    paths.len(),
                    start.elapsed()
                ),
                Err(error) => eprintln!(
                    "dense {mode} side={side}, failed after {:?}: {error}",
                    start.elapsed()
                ),
            }
        }
    }
}

const TAGS: [u32; 5] = [0x8e1630, 0x8e1640, 0x8e1650, 0x8e1660, 0x8e1670];
const SIDE_SAMPLE: usize = 64;
const PIXELS: usize = SIDE_SAMPLE * SIDE_SAMPLE;

struct Stage {
    phase: Rc<Cell<usize>>,
    exposed_cap: bool,
}

impl Render for Stage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let phase = self.phase.get();
        let exposed_cap = self.exposed_cap;
        div().size_full().bg(rgb(BG)).child(
            canvas(
                |_, _, _| (),
                move |bounds, (), w, _| {
                    let scale = w.scale_factor();
                    let center = bounds.center();
                    // A loop that crosses the vertical tile boundary several times,
                    // including a turn and a self-intersection at (0, 0).
                    let points: &[(i32, i32)] = if exposed_cap {
                        &[(-19, 7), (0, 0), (19, 7)]
                    } else {
                        &[
                            (-28, -19),
                            (28, 19),
                            (24, -23),
                            (-24, 23),
                            (-28, -19),
                            (28, 19),
                        ]
                    };
                    let points: Vec<_> = points.iter().map(|&(x, y)| Point { x, y }).collect();
                    if (1..=3).contains(&phase) {
                        let regions = [-96, 0].map(|x| Region {
                            x,
                            y: -96,
                            width: 96,
                            height: 192,
                        });
                        let parts = if phase == 1 {
                            build_partition(&points, regions, center, scale)
                        } else {
                            build_polygon_partition(&points, regions, center, scale, phase == 3)
                        }
                        .unwrap();
                        assert_eq!(parts.len(), 2);
                        for (bounds, path) in parts {
                            w.with_content_mask(Some(ContentMask { bounds }), |w| {
                                w.paint_path(path, rgba(RGBA))
                            });
                        }
                    } else {
                        let mark = Mark {
                            style: Style {
                                brush: Brush::Marker,
                                width: STRESS_WIDTH.try_into().unwrap(),
                                rgb: [255; 3],
                                ..Style::default()
                            },
                            geometry: Geometry::Stroke(points),
                        };
                        let paths = build_paths_with_stroke_fill(
                            &mark,
                            center,
                            scale,
                            FillOptions::non_zero(),
                        );
                        assert_eq!(paths.len(), 1);
                        for (path, color) in paths {
                            w.paint_path(path, rgba(color));
                        }
                    }
                    w.paint_quad(gpui::fill(
                        Bounds {
                            origin: bounds.origin
                                + point(
                                    bounds.size.width * 0.875 - px(6.),
                                    bounds.size.height * 0.875 - px(6.),
                                ),
                            size: size(px(12.), px(12.)),
                        },
                        rgb(TAGS[phase]),
                    ));
                },
            )
            .size_full(),
        )
    }
}

struct PixelProbe {
    cap: Capture,
    phase: Rc<Cell<usize>>,
    baseline: Option<Vec<u32>>,
    polygon: Option<Vec<u32>>,
    exposed_cap: bool,
    passed: Rc<Cell<bool>>,
    deadline: Instant,
}

impl PixelProbe {
    fn next(mut self, w: &mut Window) {
        w.on_next_frame(move |w, cx| {
            let frame = self.cap.sample(|x, y| std::array::from_fn::<_, { PIXELS + 1 }, _>(|i| {
                if i == PIXELS { (x + 3 * x / 4, y + 3 * y / 4) }
                else { (x + (i % SIDE_SAMPLE) as i32 - 32, y + (i / SIDE_SAMPLE) as i32 - 32) }
            })).unwrap();
            let phase = self.phase.get();
            if let Some((_, _, colors)) = frame && colors[PIXELS] == TAGS[phase] {
                let colors = &colors[..PIXELS];
                let crossing = colors[32 * SIDE_SAMPLE + 32];
                // Once-blended white marker on BG; double blending would be much brighter.
                assert!(crossing.to_be_bytes().into_iter().zip(0x8295a4_u32.to_be_bytes()).all(|(a,b)| a.abs_diff(b) <= 2), "crossing #{crossing:06x}");
                match phase {
                    0 => self.baseline = Some(colors.to_vec()),
                    1..=3 => {
                        let compare = |baseline: &[u32]| {
                            let changed = colors.iter().zip(baseline).filter(|(a,b)| a != b).count();
                            let near_seam = colors.iter().zip(baseline).enumerate().filter(|(i,(a,b))| (30..34).contains(&(i % SIDE_SAMPLE)) && a != b).count();
                            (changed, near_seam)
                        };
                        let (changed, near_seam) = compare(self.baseline.as_ref().unwrap());
                        eprintln!("partition cap={} phase={phase}: pixels={PIXELS}, changed={changed}, near_seam={near_seam}, ink=#{crossing:06x}, scale={}", self.exposed_cap, w.scale_factor());
                        if phase == 2 { self.polygon = Some(colors.to_vec()); }
                        if phase == 3 {
                            let (changed, near_seam) = compare(self.polygon.as_ref().unwrap());
                            eprintln!("clipping only: changed={changed}, near_seam={near_seam}");
                        }
                    }
                    _ => {
                        assert_eq!(colors, self.baseline.as_ref().unwrap());
                        self.passed.set(true);
                        cx.quit();
                        return;
                    }
                }
                self.phase.set(phase + 1);
            }
            if Instant::now() >= self.deadline {
                eprintln!("partition comparison timed out at phase {phase}");
                cx.quit();
                return;
            }
            self.next(w);
        });
        w.refresh();
    }
}

#[test]
#[ignore = "captures only the GPUI fixture and keeps all pixels in memory"]
fn partition_gpui_marker_seam_comparison() {
    compare_marker_partition(false);
}

#[test]
#[ignore = "captures only the GPUI fixture and keeps all pixels in memory"]
fn partition_gpui_marker_cap_comparison() {
    compare_marker_partition(true);
}

fn compare_marker_partition(exposed_cap: bool) {
    let passed = Rc::new(Cell::new(false));
    let result = passed.clone();
    Application::new().run(move |cx| {
        cx.open_window(
            WindowOptions {
                titlebar: None,
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(240.), px(160.)),
                    cx,
                ))),
                ..Default::default()
            },
            move |w, cx| {
                let phase = Rc::new(Cell::new(0));
                let render_phase = phase.clone();
                w.on_next_frame(move |w, _| {
                    let RawWindowHandle::Win32(raw) = w.window_handle().unwrap().as_raw() else {
                        unreachable!()
                    };
                    let cap = Capture::new(HWND(raw.hwnd.get() as _)).unwrap();
                    PixelProbe {
                        cap,
                        phase,
                        baseline: None,
                        polygon: None,
                        exposed_cap,
                        passed: result,
                        deadline: Instant::now() + Duration::from_secs(6),
                    }
                    .next(w);
                });
                cx.new(|_| Stage {
                    phase: render_phase,
                    exposed_cap,
                })
            },
        )
        .unwrap();
    });
    assert!(passed.get());
}
