use crate::core::{Brush, Button, Geometry, Mark, Outline, Point, ShapeContour, ShapeFill};
use gpui::{
    Context, FocusHandle, MouseButton, PathBuilder, Pixels, Render, Window, canvas, div, point,
    prelude::*, px, rgba,
};
use std::rc::Rc;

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

pub(crate) struct MarkupCanvas {
    marks: Rc<Vec<Mark>>,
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

impl Render for MarkupCanvas {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let marks = self.marks.clone();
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
                let action = match (m.control, e.keystroke.key.as_str()) {
                    (true, "z") => CanvasAction::Undo,
                    (true, "y") => CanvasAction::Redo,
                    (false, "escape") => CanvasAction::Escape,
                    (false, "tab" | "f6") => CanvasAction::FocusPanel,
                    _ => return,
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
                    for mark in marks.iter() {
                        paint(mark, bounds.origin, window);
                    }
                },
            )
            .size_full(),
        )
    }
}

fn stroke_metrics(brush: Brush, width: f32) -> (f32, u8) {
    (if brush == Brush::Marker { width * 3. } else { width }, brush.opacity())
}

#[cfg(test)]
#[test]
fn gpui_pen_and_marker_differ_at_the_same_selected_width() {
    for width in [3., 5., 8.] {
        assert_eq!(stroke_metrics(Brush::Pen, width), (width, 255));
        let (diameter, alpha) = stroke_metrics(Brush::Marker, width);
        assert_eq!(diameter, 3. * width);
        assert!((1..255).contains(&alpha));
    }
}

fn paint(mark: &Mark, origin: gpui::Point<Pixels>, w: &mut Window) {
    let scale = w.scale_factor();
    let pos = |x: f32, y: f32| point(origin.x + px(x / scale), origin.y + px(y / scale));
    let width = f32::from(mark.style.width.get());
    let [r, g, b] = mark.style.rgb;
    let draw = |builder: PathBuilder, alpha: u8, w: &mut Window| {
        if let Ok(path) = builder.build() {
            w.paint_path(path, rgba(u32::from_be_bytes([r, g, b, alpha])));
        }
    };
    let dot = |p: Point, diameter: f32, alpha: u8, w: &mut Window| {
        let (x, y) = (p.x as f32, p.y as f32);
        let radius = diameter / 2.;
        let mut path = PathBuilder::fill();
        let radii = point(px(radius / scale), px(radius / scale));
        path.move_to(pos(x + radius, y));
        path.arc_to(radii, px(0.), false, true, pos(x - radius, y));
        path.arc_to(radii, px(0.), false, true, pos(x + radius, y));
        path.close();
        draw(path, alpha, w);
    };
    match &mark.geometry {
        Geometry::Stroke(points) => {
            let Some(first) = points.first() else { return };
            let (diameter, alpha) = stroke_metrics(mark.style.brush, width);
            if points.len() == 1 {
                dot(*first, diameter, alpha, w);
                return;
            }
            let mut path = PathBuilder::stroke(px(diameter / scale));
            path.move_to(pos(first.x as f32, first.y as f32));
            for p in &points[1..] {
                path.line_to(pos(p.x as f32, p.y as f32));
            }
            draw(path, alpha, w);
        }
        Geometry::Outline { shape, anchor, end } => {
            let (x0, x1) = (anchor.x.min(end.x) as f32, anchor.x.max(end.x) as f32);
            let (y0, y1) = (anchor.y.min(end.y) as f32, anchor.y.max(end.y) as f32);
            let dashed = mark.style.shape.contour == ShapeContour::Dashed;
            let edge_alpha = if dashed { 204 } else { 255 };
            if anchor == end {
                dot(*anchor, width, edge_alpha, w);
                return;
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
                draw(fill, alpha, w);
            }
            let mut edge = PathBuilder::stroke(px(width / scale));
            if dashed {
                edge = edge.dash_array(&[px(2.5 * width / scale), px(2. * width / scale)]);
            }
            trace(&mut edge);
            draw(edge, edge_alpha, w);
        }
    }
}
