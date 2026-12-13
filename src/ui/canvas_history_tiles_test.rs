//! In-memory proof of dirty-tile history replay; not part of the application renderer.
use super::{BG, Capture, Mark, Point, Style, comparison_image};
use crate::core::{Brush, Drawing, Geometry, Outline, Tool};
use crate::windows::render_comparison_layer;
use gpui::{
    AppContext, Bounds, Context, Pixels, Render, RenderImage, Window, canvas, div,
    point as dip_point, prelude::*, px, rgb, size,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

const SIDE: i32 = 256;
type TileId = (i32, i32);

/// A conservative rectangle in physical pixels (exclusive at right and bottom).
#[derive(Clone, Copy)]
struct Area {
    left: i64,
    top: i64,
    right: i64,
    bottom: i64,
}

impl Area {
    fn mark(mark: &Mark) -> Option<Self> {
        let endpoints;
        let points = match &mark.geometry {
            Geometry::Stroke(points) => points.as_slice(),
            Geometry::Outline { anchor, end, .. } => {
                endpoints = [*anchor, *end];
                &endpoints
            }
        };
        let first = points.first()?;
        let (mut left, mut top) = (i64::from(first.x), i64::from(first.y));
        let (mut right, mut bottom) = (left, top);
        for p in points {
            left = left.min(i64::from(p.x));
            top = top.min(i64::from(p.y));
            right = right.max(i64::from(p.x));
            bottom = bottom.max(i64::from(p.y));
        }
        let width = i64::from(mark.style.width.get());
        let radius_twice =
            if matches!(&mark.geometry, Geometry::Stroke(_)) && mark.style.brush == Brush::Marker {
                3 * width
            } else {
                width
            };
        // Round up the radius plus the renderer's half-pixel antialiasing reach.
        let pad = (radius_twice + 2) / 2;
        Some(Self {
            left: left - pad,
            top: top - pad,
            right: right + pad + 1,
            bottom: bottom + pad + 1,
        })
    }

    fn clip(self, other: Self) -> Option<Self> {
        let area = Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        (area.left < area.right && area.top < area.bottom).then_some(area)
    }

    fn tile_ids(self) -> impl Iterator<Item = TileId> {
        let side = i64::from(SIDE);
        (self.top / side..=(self.bottom - 1) / side).flat_map(move |row| {
            (self.left / side..=(self.right - 1) / side).map(move |col| (col as i32, row as i32))
        })
    }
}

#[derive(Default)]
struct TiledHistory {
    extent: Option<(i32, i32)>,
    marks: Vec<Mark>,
    tiles: BTreeMap<TileId, Vec<u32>>,
}

fn translated(mark: &Mark, x: i32, y: i32) -> Mark {
    let translate = |p: Point| Point {
        x: p.x
            .checked_sub(x)
            .expect("test fixture X fits after translation"),
        y: p.y
            .checked_sub(y)
            .expect("test fixture Y fits after translation"),
    };
    let geometry = match &mark.geometry {
        Geometry::Stroke(points) => {
            Geometry::Stroke(points.iter().copied().map(translate).collect())
        }
        &Geometry::Outline { shape, anchor, end } => Geometry::Outline {
            shape,
            anchor: translate(anchor),
            end: translate(end),
        },
    };
    Mark {
        style: mark.style,
        geometry,
    }
}

impl TiledHistory {
    fn update(&mut self, extent: (i32, i32), marks: &[Mark]) -> BTreeSet<TileId> {
        let (width, height) = extent;
        assert!(width > 0 && height > 0);
        if self.extent != Some(extent) {
            self.tiles.clear();
            self.marks.clear();
            self.extent = Some(extent);
        }
        let common = self
            .marks
            .iter()
            .zip(marks)
            .take_while(|(a, b)| a == b)
            .count();
        let viewport = Area {
            left: 0,
            top: 0,
            right: i64::from(width),
            bottom: i64::from(height),
        };
        let dirty: BTreeSet<_> = self.marks[common..]
            .iter()
            .chain(&marks[common..])
            .filter_map(Area::mark)
            .filter_map(|bounds| bounds.clip(viewport))
            .flat_map(Area::tile_ids)
            .collect();
        if common == marks.len() && common == self.marks.len() {
            return dirty;
        }
        let bounds: Vec<_> = marks.iter().map(Area::mark).collect();
        for &(col, row) in &dirty {
            let (x, y) = (col * SIDE, row * SIDE);
            let (w, h) = Self::size(extent, (col, row));
            let tile = Area {
                left: i64::from(x),
                top: i64::from(y),
                right: i64::from(x) + w as i64,
                bottom: i64::from(y) + h as i64,
            };
            let local: Vec<_> = marks
                .iter()
                .zip(&bounds)
                .filter(|(_, bounds)| bounds.and_then(|b| b.clip(tile)).is_some())
                .map(|(mark, _)| translated(mark, x, y))
                .collect();
            if local.is_empty() {
                self.tiles.remove(&(col, row));
                continue;
            }
            let pixels = self
                .tiles
                .entry((col, row))
                .or_insert_with(|| vec![0; w * h]);
            render_comparison_layer(pixels, w, h, &local).unwrap();
            if pixels.iter().all(|&pixel| pixel == 0) {
                self.tiles.remove(&(col, row));
            }
        }
        self.marks.truncate(common);
        self.marks.extend_from_slice(&marks[common..]);
        dirty
    }

    fn size((width, height): (i32, i32), (col, row): TileId) -> (usize, usize) {
        (
            (width - col * SIDE).min(SIDE) as usize,
            (height - row * SIDE).min(SIDE) as usize,
        )
    }

    fn assert_matches_full(&self, marks: &[Mark]) {
        let (width, height) = self.extent.unwrap();
        let mut full = vec![0; width as usize * height as usize];
        render_comparison_layer(&mut full, width as usize, height as usize, marks).unwrap();
        for (y, row) in full.chunks_exact(width as usize).enumerate() {
            for (col, strip) in row.chunks(SIDE as usize).enumerate() {
                let id = (col as i32, (y / SIDE as usize) as i32);
                if let Some(tile) = self.tiles.get(&id) {
                    let start = (y % SIDE as usize) * strip.len();
                    if let Some(x) = strip.iter().zip(&tile[start..]).position(|(a, b)| a != b) {
                        panic!(
                            "tile {id:?}, pixel ({}, {y}): full={:08x}, tile={:08x}",
                            col * SIDE as usize + x,
                            strip[x],
                            tile[start + x]
                        );
                    }
                } else if let Some(x) = strip.iter().position(|&p| p != 0) {
                    panic!(
                        "missing tile {id:?}, nonzero pixel ({}, {y})",
                        col * SIDE as usize + x
                    );
                }
            }
        }
    }
}

fn point(x: i32, y: i32) -> Point {
    Point { x, y }
}

fn finish(drawing: &mut Drawing, tool: Tool, style: Style, points: &[Point]) {
    assert!(drawing.begin(crate::core::Button::Primary, tool, style, points[0]));
    for &p in &points[1..points.len() - 1] {
        assert!(drawing.drag(p));
    }
    assert!(
        drawing
            .release(crate::core::Button::Primary, *points.last().unwrap())
            .is_some()
    );
}

fn marks(drawing: &Drawing) -> Vec<Mark> {
    drawing.marks().cloned().collect()
}

#[test]
fn history_tiles_match_full_raster_after_overlaps_undo_redo_and_resize() {
    let red = Style {
        brush: Brush::Marker,
        rgb: [240, 20, 30],
        width: 8.try_into().unwrap(),
        ..Style::default()
    };
    let blue = Style {
        rgb: [10, 70, 230],
        ..red
    };
    let mut drawing = Drawing::default();
    finish(
        &mut drawing,
        Tool::Freehand,
        red,
        &[
            point(-24, 240),
            point(512, 264),
            point(32, 312),
            point(500, 40),
        ],
    );
    finish(
        &mut drawing,
        Tool::Outline(Outline::Ellipse),
        Style::default(),
        &[point(242, 182), point(582, 348)],
    );
    let initial = marks(&drawing);
    let mut tiles = TiledHistory::default();
    let extent = (775, 609);
    tiles.update(extent, &initial);
    tiles.assert_matches_full(&initial);
    let untouched = tiles.tiles[&(2, 0)].as_ptr();
    finish(
        &mut drawing,
        Tool::Freehand,
        blue,
        &[
            point(20, 256),
            point(292, 256),
            point(255, 212),
            point(255, 299),
        ],
    );
    let added = marks(&drawing);
    assert_eq!(
        tiles.update(extent, &added),
        BTreeSet::from([(0, 0), (0, 1), (1, 0), (1, 1)])
    );
    tiles.assert_matches_full(&added);
    assert_ne!(tiles.tiles[&(0, 1)], {
        let mut before = TiledHistory::default();
        before.update(extent, &initial);
        before.tiles.remove(&(0, 1)).unwrap()
    });
    assert_eq!(tiles.tiles[&(2, 0)].as_ptr(), untouched);
    assert!(drawing.undo());
    let undone = marks(&drawing);
    tiles.update(extent, &undone);
    assert_eq!(undone, initial);
    tiles.assert_matches_full(&undone);
    assert!(drawing.redo_completed());
    let redone = marks(&drawing);
    tiles.update(extent, &redone);
    assert_eq!(redone, added);
    tiles.assert_matches_full(&redone);
    assert!(tiles.update(extent, &redone).is_empty());
    tiles.update((517, 275), &redone);
    tiles.assert_matches_full(&redone);
    tiles.update((517, 275), &[]);
    assert!(tiles.tiles.is_empty());
}

struct TileStage {
    images: Vec<(Bounds<Pixels>, Arc<RenderImage>)>,
    paths: Vec<Mark>,
    tag: u32,
}

impl Render for TileStage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let images = self.images.clone();
        let paths = self.paths.clone();
        let tag = self.tag;
        div().size_full().bg(rgb(BG)).child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    for (rect, image) in &images {
                        window
                            .paint_image(*rect, Default::default(), image.clone(), 0, false)
                            .unwrap();
                    }
                    for mark in &paths {
                        for (path, color) in
                            super::super::build_paths(mark, bounds.origin, window.scale_factor())
                        {
                            window.paint_path(path, gpui::rgba(color));
                        }
                    }
                    window.paint_quad(gpui::fill(
                        Bounds {
                            origin: dip_point(bounds.origin.x + px(4.), bounds.origin.y + px(4.)),
                            size: size(px(20.), px(20.)),
                        },
                        rgb(tag),
                    ));
                },
            )
            .size_full(),
        )
    }
}

struct UploadProbe {
    cap: Capture,
    view: gpui::Entity<TileStage>,
    tiles: TiledHistory,
    marks: Vec<Mark>,
    reference: Option<[u32; 12]>,
    retired: Vec<Arc<RenderImage>>,
    vector: Option<[u32; 12]>,
    deadline: Instant,
    passed: Rc<RefCell<bool>>,
}

const FULL_TAG: u32 = 0x316a86;
const TILE_TAG: u32 = 0x8a742e;
const VECTOR_TAG: u32 = TILE_TAG + 2;

fn sprite_bounds(x: i32, y: i32, w: usize, h: usize, scale: f32) -> Bounds<Pixels> {
    Bounds {
        origin: dip_point(px(x as f32 / scale), px(y as f32 / scale)),
        size: size(px(w as f32 / scale), px(h as f32 / scale)),
    }
}

impl UploadProbe {
    fn next(mut self, window: &mut Window) {
        window.on_next_frame(move |window, cx| {
            let (width, height) = self.tiles.extent.unwrap();
            let scale = window.scale_factor();
            let sample = self
                .cap
                .sample(|x, y| {
                    let at = |sx, sy| (sx * (2 * x) / width, sy * (2 * y) / height);
                    [
                        at(254, 120),
                        at(255, 120),
                        at(256, 120),
                        at(257, 120),
                        at(255, 124),
                        at(256, 124),
                        at(128, 80),
                        at(450, 100),
                        at(190, 105),
                        at(190, 106),
                        at(190, 107),
                        at(190, 108),
                        at((14. * scale) as i32, (14. * scale) as i32),
                    ]
                })
                .unwrap();
            if let Some((_, _, pixels)) = sample {
                let tag = pixels[12];
                let observed: [u32; 12] = pixels[..12].try_into().unwrap();
                if self.vector.is_none() && tag == VECTOR_TAG {
                    self.vector = Some(observed);
                    let w = width as usize;
                    let h = height as usize;
                    let mut full = vec![0; w * h];
                    render_comparison_layer(&mut full, w, h, &self.marks).unwrap();
                    let full_image = comparison_image(w as u32, h as u32, &full, cx);
                    self.view.update(cx, |stage, cx| {
                        stage.paths.clear();
                        stage.images = vec![(sprite_bounds(0, 0, w, h, scale), full_image)];
                        stage.tag = FULL_TAG;
                        cx.notify();
                    });
                } else if self.reference.is_none() && tag == FULL_TAG && self.vector.is_some() {
                    assert!(
                        observed[..6].iter().all(|&p| p != BG),
                        "reference must exercise both sides of seam: {observed:x?}"
                    );
                    assert_eq!(observed[6..8], [BG; 2]);
                    self.reference = Some(observed);
                    let started = Instant::now();
                    let tiled_images = self
                        .tiles
                        .tiles
                        .iter()
                        .map(|(&id, pixels)| {
                            let (w, h) = TiledHistory::size((width, height), id);
                            let image = comparison_image(w as u32, h as u32, pixels, cx);
                            (sprite_bounds(id.0 * SIDE, id.1 * SIDE, w, h, scale), image)
                        })
                        .collect();
                    self.retired = self.view.update(cx, |stage, cx| {
                        let old = std::mem::replace(&mut stage.images, tiled_images);
                        stage.tag = TILE_TAG;
                        cx.notify();
                        old.into_iter().map(|(_, image)| image).collect()
                    });
                    eprintln!(
                        "tiled decode: {:?}, marks={}, extent={width}x{height}, scale={scale}",
                        started.elapsed(),
                        self.marks.len()
                    );
                } else if let Some(reference) = self.reference
                    && tag == TILE_TAG
                {
                    assert_eq!(
                        observed, reference,
                        "GPUI texture seam differs from full sprite"
                    );
                    for image in self.retired.drain(..) {
                        window.drop_image(image).unwrap();
                    }
                    // Verify a subsequent frame still uses the current tiles after removing the old sprite.
                    self.view.update(cx, |stage, cx| {
                        stage.tag = TILE_TAG + 1;
                        cx.notify();
                    });
                } else if let Some(reference) = self.reference
                    && tag == TILE_TAG + 1
                {
                    assert_eq!(observed, reference);
                    let vector = self.vector.unwrap();
                    eprintln!(
                        "same-mark switch, edge samples (vector -> raster): {:06x?} -> {:06x?}",
                        &vector[8..],
                        &reference[8..]
                    );
                    eprintln!(
                        "same-mark switch, seam and overlay samples: {:06x?} -> {:06x?}",
                        &vector[..6],
                        &reference[..6]
                    );
                    *self.passed.borrow_mut() = true;
                    cx.quit();
                    return;
                }
            }
            assert!(
                Instant::now() < self.deadline,
                "timed out waiting for tagged tile frame: {sample:x?}"
            );
            self.next(window);
        });
        window.refresh();
    }
}

#[test]
#[ignore = "opens and captures only its own synthetic GPUI tile window"]
fn wgc_history_tile_upload_matches_full_sprite() {
    let passed = Rc::new(RefCell::new(false));
    let output = passed.clone();
    gpui::Application::new().run(move |cx| {
        cx.open_window(
            gpui::WindowOptions {
                titlebar: None,
                window_bounds: Some(gpui::WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(576.), px(352.)),
                    cx,
                ))),
                ..Default::default()
            },
            move |window, cx| {
                let stage = cx.new(|_| TileStage {
                    images: Vec::new(),
                    paths: Vec::new(),
                    tag: 0,
                });
                let view = stage.clone();
                window.on_next_frame(move |window, cx| {
                    let scale = window.scale_factor();
                    let physical = super::super::physical;
                    let viewport = window.viewport_size();
                    let size = physical(dip_point(viewport.width, viewport.height), scale);
                    let extent = (size.x, size.y);
                    assert!(extent.0 > 450 && extent.1 > 130);
                    let mut drawing = Drawing::default();
                    let style = Style {
                        brush: Brush::Marker,
                        rgb: [220, 150, 40],
                        width: 8.try_into().unwrap(),
                        ..Style::default()
                    };
                    finish(
                        &mut drawing,
                        Tool::Freehand,
                        style,
                        &[point(180, 118), point(335, 123)],
                    );
                    finish(
                        &mut drawing,
                        Tool::Freehand,
                        Style {
                            rgb: [70, 30, 225],
                            ..style
                        },
                        &[point(240, 108), point(273, 135)],
                    );
                    let marks = marks(&drawing);
                    let mut tiles = TiledHistory::default();
                    assert_eq!(tiles.update(extent, &marks).len(), 2);
                    view.update(cx, |stage, cx| {
                        stage.paths = marks.clone();
                        stage.tag = VECTOR_TAG;
                        cx.notify();
                    });
                    let RawWindowHandle::Win32(raw) = window.window_handle().unwrap().as_raw()
                    else {
                        unreachable!()
                    };
                    let cap = Capture::new(windows::Win32::Foundation::HWND(raw.hwnd.get() as _))
                        .unwrap();
                    UploadProbe {
                        cap,
                        view,
                        tiles,
                        marks,
                        reference: None,
                        retired: Vec::new(),
                        vector: None,
                        deadline: Instant::now() + Duration::from_secs(6),
                        passed: output,
                    }
                    .next(window);
                });
                stage
            },
        )
        .unwrap();
    });
    assert!(*passed.borrow());
}

#[test]
#[ignore = "headless CPU comparison; no capture or GPU upload"]
fn history_tiles_sparse_rebuild_cost() {
    gpui::Application::headless().run(|cx| {
        for extent @ (width, height) in [(1920, 1080), (3840, 2160)] {
            let mut drawing = Drawing::default();
            let style = Style { brush: Brush::Marker, width: 8.try_into().unwrap(), ..Style::default() };
            for i in 0..128 {
                let x = (i % 16) * (width - 160) / 15 + 24;
                let y = (i / 16) * (height - 120) / 7 + 24;
                let points: Vec<_> = (0..96).map(|j| point(x + (j % 23) * 4, y + if j % 2 == 0 { 8 } else { -8 })).collect();
                finish(&mut drawing, Tool::Freehand, style, &points);
            }
            let base = marks(&drawing);
            finish(&mut drawing, Tool::Freehand, style, &[point(240, 250), point(300, 270)]);
            let added = marks(&drawing);
            let mut tiled = TiledHistory::default();
            tiled.update(extent, &base);
            tiled.assert_matches_full(&base);
            for (label, expected) in [("commit", &added), ("undo", &base), ("redo", &added)] {
                let start = Instant::now();
                let dirty = tiled.update(extent, expected);
                let raster = start.elapsed();
                assert_eq!(dirty.len(), 4);
                for &id in &dirty {
                    if let Some(pixels) = tiled.tiles.get(&id) {
                        let (w, h) = TiledHistory::size(extent, id);
                        let image = comparison_image(w as u32, h as u32, pixels, cx);
                        assert_eq!(image.as_bytes(0).unwrap().len(), pixels.len() * 4);
                    }
                }
                let tiled_cpu = start.elapsed();
                let start = Instant::now();
                let mut full = vec![0; width as usize * height as usize];
                render_comparison_layer(&mut full, width as usize, height as usize, expected).unwrap();
                let full_image = comparison_image(width as u32, height as u32, &full, cx);
                assert_eq!(full_image.as_bytes(0).unwrap().len(), full.len() * 4);
                let full_cpu = start.elapsed();
                tiled.assert_matches_full(expected);
                eprintln!("{width}x{height} {label}: {} tiles, raster={raster:?}, tiled CPU={tiled_cpu:?}, full CPU={full_cpu:?}", dirty.len());
            }
        }
        cx.quit();
    });
}
