use crate::core::{Brush, Button, Geometry, Mark, Outline, Point, ShapeContour, ShapeFill};
use gpui::{
    Context, FillOptions, FocusHandle, MouseButton, PathBuilder, Pixels, Render, Window,
    canvas, div, point, prelude::*, px, rgba,
};
use lyon_tessellation::{
    BuffersBuilder, FillTessellator, TessellationError, VertexBuffers,
    geometry_builder::Positions,
    math::Point as LyonPoint,
    path::{BuilderImpl, Path as LyonPath, builder::WithSvg},
};
use std::{cell::RefCell, rc::Rc};

#[cfg(test)]
use gpui::PathStyle;

type PaintedPath = (gpui::Path<Pixels>, u32);

/// Retain tessellated paths in paint order. A gesture changes only the tail;
/// undo/redo and viewport changes must not reuse a stale path.
#[derive(Default)]
struct StrokePaths {
    viewport: Option<(gpui::Point<Pixels>, f32)>,
    paths: Vec<(Mark, Vec<PaintedPath>)>,
}

impl StrokePaths {
    fn sync(&mut self, marks: &[Mark], origin: gpui::Point<Pixels>, scale: f32) -> usize {
        self.sync_with(marks, origin, scale, |mark| build_paths(mark, origin, scale))
    }

    fn sync_with(&mut self, marks: &[Mark], origin: gpui::Point<Pixels>, scale: f32,
        mut build: impl FnMut(&Mark) -> Vec<PaintedPath>,
    ) -> usize {
        if self.viewport != Some((origin, scale)) {
            self.paths.clear();
            self.viewport = Some((origin, scale));
        }
        let unchanged = self.paths.iter().zip(marks).take_while(|((old, _), mark)| old == *mark).count();
        self.paths.truncate(unchanged);
        self.paths.extend(marks[unchanged..].iter().map(|mark| {
            (mark.clone(), build(mark))
        }));
        unchanged
    }

    fn paint(&mut self, marks: &[Mark], origin: gpui::Point<Pixels>, window: &mut Window) {
        self.sync(marks, origin, window.scale_factor());
        for (_, paths) in &self.paths {
            for (path, color) in paths {
                window.paint_path(path.clone(), rgba(*color));
            }
        }
    }
}

#[cfg(test)]
#[derive(Default)]
struct SceneProbe {
    phase: u8,
    samples: Vec<(std::time::Duration, std::time::Instant)>,
    history: Option<std::sync::Arc<gpui::RenderImage>>,
}

#[cfg(all(test, target_os = "windows"))]
#[path = "canvas_capture_test.rs"]
mod capture_test;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CanvasAction {
    Down(Button, Point),
    Move(Point, bool),
    Up(Button, Point, bool),
    Aspect(bool),
    Undo,
    Redo,
    Escape,
    FocusPanel,
}

pub(crate) fn history_action(key: &gpui::Keystroke) -> Option<CanvasAction> {
    let m = key.modifiers;
    if !m.control || m.alt || m.platform || m.shift {
        return None;
    }
    match key.key.as_str() {
        "z" => Some(CanvasAction::Undo),
        "y" => Some(CanvasAction::Redo),
        _ => None,
    }
}

pub(crate) struct MarkupCanvas {
    marks: Rc<Vec<Mark>>,
    stroke_paths: Rc<RefCell<StrokePaths>>,
    #[cfg(test)]
    scene_probe: Option<Rc<RefCell<SceneProbe>>>,
    dispatch: Rc<dyn Fn(CanvasAction)>,
    focus: FocusHandle,
}

impl MarkupCanvas {
    pub(crate) fn new(
        dispatch: impl Fn(CanvasAction) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus);
        Self {
            marks: Rc::default(),
            stroke_paths: Rc::default(),
            #[cfg(test)]
            scene_probe: None,
            dispatch: Rc::new(dispatch),
            focus,
        }
    }

    pub(crate) fn replace_marks(&mut self, marks: Vec<Mark>, cx: &mut Context<Self>) {
        self.marks = Rc::new(marks);
        cx.notify();
    }
}

fn physical(p: gpui::Point<Pixels>, scale: f32) -> Point {
    Point {
        x: (f32::from(p.x) * scale).round() as i32,
        y: (f32::from(p.y) * scale).round() as i32,
    }
}

#[cfg(test)]
thread_local! {
    // A lifecycle fixture can observe the next actual paint without reading screen pixels.
    pub(crate) static NEXT_LIFECYCLE_PAINT: RefCell<Option<Option<usize>>> = const { RefCell::new(None) };
}

impl Render for MarkupCanvas {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let marks = self.marks.clone();
        let stroke_paths = self.stroke_paths.clone();
        #[cfg(test)]
        let scene_probe = self.scene_probe.clone();
        let mut root = div()
            .size_full()
            .track_focus(&self.focus)
            .on_modifiers_changed(cx.listener(|this, e: &gpui::ModifiersChangedEvent, _, _| {
                (this.dispatch)(CanvasAction::Aspect(e.modifiers.shift))
            }))
            .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                let m = e.keystroke.modifiers;
                if m.alt || m.platform || m.shift {
                    return;
                }
                let action = if m.control {
                    let Some(action) = history_action(&e.keystroke) else { return };
                    action
                } else {
                    match e.keystroke.key.as_str() {
                        "escape" => CanvasAction::Escape,
                        "tab" | "f6" => CanvasAction::FocusPanel,
                        _ => return,
                    }
                };
                (this.dispatch)(action);
                window.prevent_default();
                cx.stop_propagation();
            }))
            .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, w, _| {
                (this.dispatch)(CanvasAction::Move(
                    physical(e.position, w.scale_factor()),
                    e.modifiers.shift,
                ))
            }));
        for (mouse, button) in [
            (MouseButton::Left, Button::Primary),
            (MouseButton::Right, Button::Secondary),
        ] {
            let up = move |this: &mut Self,
                           e: &gpui::MouseUpEvent,
                           w: &mut Window,
                           _: &mut Context<Self>| {
                (this.dispatch)(CanvasAction::Up(
                    button,
                    physical(e.position, w.scale_factor()),
                    e.modifiers.shift,
                ))
            };
            root = root
                .on_mouse_down(
                    mouse,
                    cx.listener(move |this, e: &gpui::MouseDownEvent, w, _| {
                        w.focus(&this.focus);
                        (this.dispatch)(CanvasAction::Down(
                            button,
                            physical(e.position, w.scale_factor()),
                        ));
                    }),
                )
                .on_mouse_up(mouse, cx.listener(up))
                .on_mouse_up_out(mouse, cx.listener(up));
        }
        root.child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    #[cfg(test)]
                    let started = scene_probe.as_ref().map(|_| std::time::Instant::now());
                    #[cfg(test)]
                    if let Some(image) = scene_probe.as_ref().and_then(|probe| probe.borrow().history.clone()) {
                        window.paint_image(bounds, Default::default(), image, 0, false)
                            .expect("paint synthetic history layer");
                    }
                    stroke_paths.borrow_mut().paint(&marks, bounds.origin, window);
                    #[cfg(test)]
                    NEXT_LIFECYCLE_PAINT.with_borrow_mut(|next| {
                        if next == &Some(None) {
                            *next = Some(Some(marks.len()));
                        }
                    });
                    #[cfg(test)]
                    if let (Some(probe), Some(started)) = (&scene_probe, started) {
                        let prepared = std::time::Instant::now();
                        let elapsed = prepared.duration_since(started);
                        let mut probe = probe.borrow_mut();
                        if let Ok(index) = u8::try_from(probe.samples.len() + 1) {
                            probe.samples.push((elapsed, prepared));
                            let id = u32::from_be_bytes([0, 0xa7, probe.phase, index]);
                            // Identify this paint in the captured image, away from ink samples.
                            let origin = point(
                                bounds.origin.x + bounds.size.width * 0.875 - px(6.),
                                bounds.origin.y + bounds.size.height * 0.875 - px(6.),
                            );
                            window.paint_quad(gpui::fill(
                                gpui::Bounds { origin, size: gpui::size(px(12.), px(12.)) },
                                gpui::rgb(id),
                            ));
                        }
                    }
                },
            )
            .size_full(),
        )
    }
}

fn stroke_metrics(brush: Brush, width_dip: f32, scale: f32) -> (f32, u8) {
    // Centers are physical pixels. Convert the diameter to the same units
    // before the contour (including its caps) is mapped back to logical DIP.
    (width_dip * scale, brush.opacity())
}

#[cfg(test)]
#[test]
fn gpui_pen_and_marker_differ_at_the_same_selected_width() {
    for width in [2., 4., 8.] {
        for scale in [1., 1.25, 2.25] {
            for (brush, expected) in [(Brush::Pen, 255), (Brush::Marker, 107)] {
                let (diameter, alpha) = stroke_metrics(brush, width, scale);
                assert_eq!((diameter / scale, alpha), (width, expected));
            }
        }
    }
}

#[test]
fn tessellation_cache_invalidates_changed_tail_and_viewport() {
    let mut drawing = crate::core::Drawing::default();
    let style = crate::core::Style::default();
    let p = Point { x: 10, y: 10 };
    assert!(drawing.begin(Button::Primary, crate::core::Tool::Freehand, style, p));
    assert_eq!(drawing.release(Button::Primary, Point { x: 30, y: 10 }), Some(true));
    assert!(drawing.begin(Button::Primary, crate::core::Tool::Freehand, style, p));
    let mut cache = StrokePaths::default();
    let origin = point(px(0.), px(0.));
    let mut sync = |d: &crate::core::Drawing, origin, scale| {
        cache.sync(&d.marks().cloned().collect::<Vec<_>>(), origin, scale)
    };
    assert_eq!(sync(&drawing, origin, 1.), 0);
    assert!(drawing.drag(Point { x: 40, y: 20 }));
    assert_eq!(sync(&drawing, origin, 1.), 1);
    assert!(drawing.undo());
    assert_eq!(sync(&drawing, origin, 1.), 1);
    assert!(drawing.undo());
    assert_eq!(sync(&drawing, origin, 1.), 0);
    assert!(drawing.redo_completed());
    assert_eq!(sync(&drawing, origin, 1.), 0);
    assert_eq!(sync(&drawing, origin, 1.), 1);
    assert_eq!(sync(&drawing, origin, 2.25), 0);
    assert_eq!(sync(&drawing, point(px(1.), px(0.)), 2.25), 0);
}

#[cfg(test)]
fn coarse_stroke_comparison() -> bool {
    std::env::var_os("HIGHLIGHT_TEST_COARSE_STROKE").is_some()
}

fn build_paths(mark: &Mark, origin: gpui::Point<Pixels>, scale: f32) -> Vec<PaintedPath> {
    let fill = FillOptions::non_zero();
    #[cfg(test)]
    let fill = if coarse_stroke_comparison() {
        fill.with_tolerance(0.25 / scale)
    } else {
        fill
    };
    build_paths_with_stroke_fill(mark, origin, scale, fill)
}

fn stroke_union_contour(
    centers: impl Iterator<Item = Point>,
    segments: impl Iterator<Item = (Point, Point)>,
    radius: f32,
    pos: impl Fn(f32, f32) -> gpui::Point<Pixels>,
) -> WithSvg<BuilderImpl> {
    let mut path = LyonPath::builder().with_svg();
    let pos = |x, y| -> LyonPoint { pos(x, y).into() };
    let tangent = radius * 0.552_284_8; // cubic approximation of a quarter circle
    for p in centers {
        let (x, y) = (p.x as f32, p.y as f32);
        let at = |dx, dy| pos(x + dx, y + dy);
        path.move_to(at(radius, 0.));
        path.cubic_bezier_to(at(radius, -tangent), at(tangent, -radius), at(0., -radius));
        path.cubic_bezier_to(at(-tangent, -radius), at(-radius, -tangent), at(-radius, 0.));
        path.cubic_bezier_to(at(-radius, tangent), at(-tangent, radius), at(0., radius));
        path.cubic_bezier_to(at(tangent, radius), at(radius, tangent), at(radius, 0.));
        path.close();
    }
    for (a, b) in segments {
        let (ax, ay) = (a.x as f32, a.y as f32);
        let (bx, by) = (b.x as f32, b.y as f32);
        let (dx, dy) = (bx - ax, by - ay);
        let length = dx.hypot(dy);
        if length == 0. {
            continue;
        }
        let (nx, ny) = (-dy * radius / length, dx * radius / length);
        path.move_to(pos(ax + nx, ay + ny));
        path.line_to(pos(bx + nx, by + ny));
        path.line_to(pos(bx - nx, by - ny));
        path.line_to(pos(ax - nx, ay - ny));
        path.close();
    }
    path
}

fn tessellate_stroke_union(
    contour: &LyonPath,
    options: &FillOptions,
) -> Result<VertexBuffers<LyonPoint, u32>, TessellationError> {
    let mut mesh = VertexBuffers::new();
    FillTessellator::new().tessellate_path(
        contour,
        options,
        &mut BuffersBuilder::new(&mut mesh, Positions),
    )?;
    Ok(mesh)
}

fn stroke_union_path(mesh: &VertexBuffers<LyonPoint, u32>) -> gpui::Path<Pixels> {
    // Match GPUI's fill conversion; only the temporary Lyon indices are wider.
    let mut path = gpui::Path::new(mesh.vertices.first().copied().map(Into::into).unwrap_or_default());
    let st = point(0., 1.);
    for triangle in mesh.indices.chunks_exact(3) {
        let vertex = |i: usize| mesh.vertices[triangle[i] as usize].into();
        path.push_triangle((vertex(0), vertex(1), vertex(2)), (st, st, st));
    }
    path
}

fn build_paths_with_stroke_fill(
    mark: &Mark,
    origin: gpui::Point<Pixels>,
    scale: f32,
    stroke_fill: FillOptions,
) -> Vec<PaintedPath> {
    let mut paths = Vec::new();
    let pos = |x: f32, y: f32| point(origin.x + px(x / scale), origin.y + px(y / scale));
    let width = f32::from(mark.style.width.get());
    let [r, g, b] = mark.style.rgb;
    let draw = |paths: &mut Vec<PaintedPath>, builder: PathBuilder, alpha: u8| {
        match builder.build() {
            Ok(path) => paths.push((path, u32::from_be_bytes([r, g, b, alpha]))),
            Err(_error) => {
                #[cfg(test)]
                if std::env::var_os("HIGHLIGHT_TEST_REPORT_TESSELLATION_ERROR").is_some() {
                    eprintln!("GPUI path build error: {_error:?}");
                }
            }
        }
    };
    let dot = |paths: &mut Vec<PaintedPath>, p: Point, diameter: f32, alpha: u8| {
        let (x, y) = (p.x as f32, p.y as f32);
        let radius = diameter / 2.;
        let mut path = PathBuilder::fill();
        let radii = point(px(radius / scale), px(radius / scale));
        path.move_to(pos(x + radius, y));
        path.arc_to(radii, px(0.), false, true, pos(x - radius, y));
        path.arc_to(radii, px(0.), false, true, pos(x + radius, y));
        path.close();
        draw(paths, path, alpha);
    };
    match &mark.geometry {
        Geometry::Stroke(points) => {
            let Some(first) = points.first() else { return paths };
            let (diameter, alpha) = stroke_metrics(mark.style.brush, width, scale);
            if points.len() == 1 {
                dot(&mut paths, *first, diameter, alpha);
                return paths;
            }
            // Fill the union once: a tessellated stroke blends twice where its
            // triangles overlap. Disks round the joins without a miter spike.
            // The disks and segment rectangles must have the same winding.
            let contour = stroke_union_contour(
                points.iter().copied(), points.windows(2).map(|p| (p[0], p[1])), diameter / 2., pos,
            );
            match tessellate_stroke_union(&contour.build(), &stroke_fill) {
                Ok(mesh) => paths.push((stroke_union_path(&mesh), u32::from_be_bytes([r, g, b, alpha]))),
                Err(_error) => {
                    #[cfg(test)]
                    if std::env::var_os("HIGHLIGHT_TEST_REPORT_TESSELLATION_ERROR").is_some() {
                        eprintln!("Stroke union tessellation error: {_error:?}");
                    }
                }
            }
        }
        Geometry::Outline { shape, anchor, end } => {
            let (x0, x1) = (anchor.x.min(end.x) as f32, anchor.x.max(end.x) as f32);
            let (y0, y1) = (anchor.y.min(end.y) as f32, anchor.y.max(end.y) as f32);
            let dashed = mark.style.shape.contour == ShapeContour::Dashed;
            let edge_alpha = if dashed { 204 } else { 255 };
            if anchor == end {
                dot(&mut paths, *anchor, width, edge_alpha);
                return paths;
            }
            let trace = |path: &mut PathBuilder| {
                if x0 == x1 || y0 == y1 {
                    path.move_to(pos(x0, y0));
                    path.line_to(pos(x1, y1));
                    return;
                }
                match shape {
                    Outline::Rectangle => {
                        path.move_to(pos(x0, y0));
                        path.line_to(pos(x1, y0));
                        path.line_to(pos(x1, y1));
                        path.line_to(pos(x0, y1));
                    }
                    Outline::Ellipse => {
                        let cy = (y0 + y1) / 2.;
                        let radii =
                            point(px((x1 - x0) / (2. * scale)), px((y1 - y0) / (2. * scale)));
                        path.move_to(pos(x1, cy));
                        path.arc_to(radii, px(0.), false, true, pos(x0, cy));
                        path.arc_to(radii, px(0.), false, true, pos(x1, cy));
                    }
                }
                path.close();
            };
            let alpha = match mark.style.shape.fill {
                ShapeFill::None => 0,
                ShapeFill::Translucent => 41,
                ShapeFill::Solid => 255,
            };
            if alpha != 0 && x0 != x1 && y0 != y1 {
                let mut fill = PathBuilder::fill();
                trace(&mut fill);
                draw(&mut paths, fill, alpha);
            }
            let mut edge = PathBuilder::stroke(px(width / scale));
            if dashed {
                edge = edge.dash_array(&[px(2.5 * width / scale), px(2. * width / scale)]);
            }
            trace(&mut edge);
                draw(&mut paths, edge, edge_alpha);
        }
    }
    paths
}
