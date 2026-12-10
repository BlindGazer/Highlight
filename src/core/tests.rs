use super::*;
use Button::{Primary, Secondary};

const A: Point = Point { x: -4, y: 2 };
const B: Point = Point { x: 8, y: 9 };
const FOREIGN: Point = Point { x: 20, y: 30 };
const RECT: Tool = Tool::Outline(Outline::Rectangle);

#[test]
fn palette_has_five_distinct_swatches_and_only_automatic_follows_the_theme() {
    let [automatic, ..] = InkSelection::SWATCHES;
    assert_eq!(
        InkSelection::SWATCHES,
        [
            InkSelection::Automatic,
            InkSelection::Carmine,
            InkSelection::Amber,
            InkSelection::Green,
            InkSelection::Blue,
        ]
    );
    let light = InkSelection::SWATCHES.map(|ink| ink.rgb(true));
    let dark = InkSelection::SWATCHES.map(|ink| ink.rgb(false));
    assert_eq!(automatic, InkSelection::default());
    assert_eq!(light, [
        [0x39; 3], [0xca, 0x35, 0x38], [0xd6, 0x8b, 0x04], [0x27, 0x83, 0x45], [0x24, 0x69, 0xbf],
    ]);
    assert_eq!(dark[0], [0xe6; 3]);
    assert_eq!(light[1..], dark[1..]);
    for (index, rgb) in light.into_iter().enumerate() {
        assert!(!light[..index].contains(&rgb));
    }
    for (index, rgb) in dark.into_iter().enumerate() {
        assert!(!dark[..index].contains(&rgb));
    }
    for swatch in InkSelection::SWATCHES {
        for theme in [true, false] {
            let rgb = swatch.rgb(theme);
            let custom = InkSelection::Custom(rgb);
            assert_ne!(swatch, custom);
            assert_eq!(custom.rgb(!theme), rgb);
        }
    }
}

#[test]
fn style_is_captured_when_each_stroke_begins() {
    let mut drawing = Drawing::default();
    let pen = Style::default();
    let mut selected = pen;
    assert!(drawing.begin(Primary, Tool::Freehand, selected, A));
    selected = Style {
        brush: Brush::Marker,
        rgb: [0, 200, 40],
        width: NonZeroU8::new(9).unwrap(),
        ..pen
    };
    assert_eq!(drawing.release(Primary, B), Some(true));
    assert!(drawing.begin(Primary, Tool::Freehand, selected, B));
    assert_eq!(drawing.release(Primary, A), Some(true));
    // Returning to the original tool and width must affect the next stroke only.
    assert!(drawing.begin(Primary, Tool::Freehand, pen, A));
    assert_eq!(drawing.release(Primary, B), Some(true));
    let marks: Vec<_> = drawing.marks().collect();
    assert_eq!(marks.len(), 3);
    assert_eq!(marks[2].style, pen);
    assert_eq!(marks[0].style, pen);
    assert_eq!(marks[1].style, selected);
    assert_eq!(marks[0].style.brush.opacity(), 255);
    assert!((1..255).contains(&marks[1].style.brush.opacity()));
    assert_eq!(marks[0].geometry, Geometry::Stroke(vec![A, B]));
    assert_eq!(marks[1].geometry, Geometry::Stroke(vec![B, A]));
}

#[test]
fn shape_styles_are_independent_and_survive_history() {
    let default = Style::default();
    assert_eq!(default.shape.contour, ShapeContour::Dashed);
    assert_eq!(default.shape.fill, ShapeFill::Translucent);
    let mut drawing = Drawing::default();
    let mut expected = Vec::new();
    for shape in [Outline::Rectangle, Outline::Ellipse] {
        for contour in [ShapeContour::Dashed, ShapeContour::Solid] {
            for fill in [ShapeFill::Translucent, ShapeFill::Solid, ShapeFill::None] {
                let mut selected = Style {
                    shape: ShapeStyle { contour, fill },
                    ..default
                };
                expected.push(Mark {
                    style: selected,
                    geometry: Geometry::Outline {
                        shape,
                        anchor: A,
                        end: B,
                    },
                });
                assert!(drawing.begin(Primary, Tool::Outline(shape), selected, A));
                // A different selection does not rewrite the in-progress mark.
                selected.shape.fill = if fill == ShapeFill::None {
                    ShapeFill::Solid
                } else {
                    ShapeFill::None
                };
                assert!(drawing.drag(B));
                assert_ne!(drawing.marks().last().unwrap().style, selected);
                assert_eq!(drawing.marks().last(), expected.last());
                assert_eq!(drawing.release(Primary, B), Some(false));
                assert_eq!(drawing.marks().last(), expected.last());
                assert!(drawing.undo());
                assert!(drawing.redo_completed());
                assert_eq!(drawing.marks().last(), expected.last());
            }
        }
    }
    assert!(drawing.marks().eq(expected.iter()));
}

#[test]
fn outlines_use_the_same_bounds_in_every_drag_direction_including_squares_and_circles() {
    for shape in [Outline::Rectangle, Outline::Ellipse] {
        for max in [B, Point { x: 3, y: 9 }] {
            // 12x7 and 7x7
            let upper_right = Point { x: max.x, y: A.y };
            let lower_left = Point { x: A.x, y: max.y };
            for (start, finish) in [
                (A, max),
                (max, A),
                (upper_right, lower_left),
                (lower_left, upper_right),
            ] {
                let mut drawing = Drawing::default();
                let style = Style {
                    rgb: [1, 2, 3],
                    ..Style::default()
                };
                assert!(drawing.begin(Primary, Tool::Outline(shape), style, start));
                assert!(drawing.drag(FOREIGN));
                assert_eq!(drawing.release(Primary, finish), Some(true));
                let mark = drawing.marks().next().unwrap();
                assert_eq!(mark.style, style);
                let Geometry::Outline {
                    shape: actual,
                    anchor,
                    end,
                } = mark.geometry
                else {
                    panic!("expected outline")
                };
                assert_eq!(actual, shape);
                assert_eq!(anchor, start);
                assert_eq!(Bounds::between(anchor, end), Bounds { min: A, max });
            }
        }
    }
}

#[test]
fn constrained_figures_keep_equal_sides_in_every_drag_direction() {
    let anchor = Point { x: 10, y: 10 };
    for shape in [Outline::Rectangle, Outline::Ellipse] {
        for (dx, dy, x, y) in [
            (8, 3, 18, 18),
            (3, -8, 18, 2),
            (-8, 3, 2, 18),
            (-3, -8, 2, 2),
            (8, 0, 18, 18),
            (0, -8, 18, 2),
            (0, 0, 10, 10),
        ] {
            let mut drawing = Drawing::default();
            let pointer = Point {
                x: anchor.x + dx,
                y: anchor.y + dy,
            };
            let expected = Geometry::Outline {
                shape,
                anchor,
                end: Point { x, y },
            };
            assert!(drawing.begin(Primary, Tool::Outline(shape), Style::default(), anchor));
            assert_eq!(drawing.drag_with_aspect(pointer, true), dx != 0 || dy != 0);
            assert!(!drawing.drag_with_aspect(pointer, true));
            assert_eq!(drawing.marks().last().unwrap().geometry, expected);
            assert_eq!(
                drawing.release_with_aspect(Primary, pointer, true),
                Some(false)
            );
            assert!(drawing.undo());
            assert!(drawing.redo_completed());
            assert_eq!(drawing.marks().last().unwrap().geometry, expected);
        }
    }
}

#[test]
fn square_corner_limits_both_axes_without_overflow() {
    assert_eq!(
        square_corner(
            Point {
                x: i32::MIN,
                y: i32::MAX - 2
            },
            Point {
                x: i32::MAX,
                y: i32::MAX
            },
        ),
        Point {
            x: i32::MIN + 2,
            y: i32::MAX
        }
    );
    assert_eq!(
        square_corner(
            Point {
                x: i32::MAX,
                y: i32::MIN + 2
            },
            Point {
                x: i32::MIN,
                y: i32::MIN
            },
        ),
        Point {
            x: i32::MAX - 2,
            y: i32::MIN
        }
    );
    let low = Point {
        x: i32::MIN,
        y: i32::MIN,
    };
    let high = Point {
        x: i32::MAX,
        y: i32::MAX,
    };
    assert_eq!(square_corner(low, high), high);
    assert_eq!(square_corner(high, low), low);
}

#[test]
fn aspect_changes_without_motion_use_the_latest_raw_pointer() {
    let anchor = Point { x: 10, y: 10 };
    let pointer = Point { x: 18, y: 13 };
    let moved = Point { x: 18, y: 14 };
    let square = Point { x: 18, y: 18 };
    for shape in [Outline::Rectangle, Outline::Ellipse] {
        let mut drawing = Drawing::default();
        assert!(!drawing.update_aspect(true));
        assert!(drawing.begin(Secondary, Tool::Outline(shape), Style::default(), anchor));
        assert!(drawing.drag(pointer));
        let geometry = |end| Geometry::Outline { shape, anchor, end };
        assert_eq!(drawing.marks().last().unwrap().geometry, geometry(pointer));
        assert!(drawing.update_aspect(true));
        assert_eq!(drawing.marks().last().unwrap().geometry, geometry(square));
        assert!(!drawing.drag_with_aspect(moved, true)); // Same square, new raw coordinate.
        assert_eq!(drawing.release_with_aspect(Primary, FOREIGN, false), None);
        assert!(!drawing.update_aspect(true));
        assert!(drawing.update_aspect(false));
        assert_eq!(drawing.marks().last().unwrap().geometry, geometry(moved));
        assert_eq!(drawing.release(Secondary, moved), Some(false));
        assert!(!drawing.update_aspect(true));
    }

    let mut drawing = Drawing::default();
    assert!(drawing.begin(Primary, Tool::Freehand, Style::default(), anchor));
    assert!(drawing.drag(pointer));
    assert!(!drawing.update_aspect(true));
    assert!(!drawing.update_aspect(false));
    assert_eq!(
        drawing.marks().last().unwrap().geometry,
        Geometry::Stroke(vec![anchor, pointer])
    );
}

#[test]
fn matching_release_uses_latest_constraint_and_freehand_ignores_it() {
    let anchor = Point { x: 10, y: 10 };
    let pointer = Point { x: 18, y: 13 };
    for held_on_move in [false, true] {
        let mut drawing = Drawing::default();
        assert!(drawing.begin(Secondary, RECT, Style::default(), anchor));
        assert!(drawing.drag_with_aspect(pointer, held_on_move));
        assert_eq!(
            drawing.release_with_aspect(Primary, FOREIGN, !held_on_move),
            None
        );
        assert_eq!(
            drawing.release_with_aspect(Secondary, pointer, !held_on_move),
            Some(true)
        );
        assert_eq!(
            drawing.marks().last().unwrap().geometry,
            Geometry::Outline {
                shape: Outline::Rectangle,
                anchor,
                end: if held_on_move {
                    pointer
                } else {
                    Point { x: 18, y: 18 }
                },
            }
        );
    }

    let mut drawing = Drawing::default();
    assert!(drawing.begin(Primary, Tool::Freehand, Style::default(), anchor));
    assert!(drawing.drag_with_aspect(pointer, true));
    assert_eq!(
        drawing.release_with_aspect(Primary, FOREIGN, true),
        Some(true)
    );
    assert_eq!(
        drawing.marks().last().unwrap().geometry,
        Geometry::Stroke(vec![anchor, pointer, FOREIGN])
    );
}

#[test]
fn the_first_button_owns_the_gesture_in_both_orders() {
    for (owner, other, tool, expected) in [
        (
            Primary,
            Secondary,
            Tool::Freehand,
            Geometry::Stroke(vec![A, B]),
        ),
        (
            Secondary,
            Primary,
            RECT,
            Geometry::Outline {
                shape: Outline::Rectangle,
                anchor: A,
                end: B,
            },
        ),
    ] {
        let mut drawing = Drawing::default();
        assert!(drawing.begin(owner, tool, Style::default(), A));
        assert!(!drawing.begin(other, tool, Style::default(), FOREIGN));
        assert_eq!(drawing.release(other, FOREIGN), None);
        assert!(drawing.drag(B));
        assert_eq!(drawing.release(owner, B), Some(false));
        assert!(!drawing.drag(FOREIGN));
        assert_eq!(
            drawing.marks().map(|m| &m.geometry).collect::<Vec<_>>(),
            [&expected]
        );
    }
}

#[test]
fn capture_loss_finishes_once_and_ignores_stale_release() {
    let mut drawing = Drawing::default();
    assert!(drawing.begin(Primary, Tool::Freehand, Style::default(), A));
    assert!(drawing.drag(B));
    drawing.finish();
    drawing.finish();
    assert_eq!(drawing.release(Primary, A), None);
    assert!(!drawing.drag(A));
    assert!(drawing.begin(Secondary, RECT, Style::default(), B));
    assert_eq!(drawing.release(Secondary, A), Some(true));
    assert_eq!(
        drawing.marks().map(|m| &m.geometry).collect::<Vec<_>>(),
        [
            &Geometry::Stroke(vec![A, B]),
            &Geometry::Outline {
                shape: Outline::Rectangle,
                anchor: B,
                end: A
            }
        ]
    );
}

#[test]
fn stroke_and_active_frame_use_independent_geometry() {
    let mut drawing = Drawing::default();
    assert!(drawing.begin(Primary, Tool::Freehand, Style::default(), A));
    assert_eq!(drawing.release(Primary, B), Some(true));
    assert!(drawing.begin(Secondary, RECT, Style::default(), B));
    assert!(drawing.drag(A));
    assert_eq!(
        drawing
            .marks()
            .map(|mark| &mark.geometry)
            .collect::<Vec<_>>(),
        [
            &Geometry::Stroke(vec![A, B]),
            &Geometry::Outline {
                shape: Outline::Rectangle,
                anchor: B,
                end: A
            },
        ]
    );
}

fn complete(drawing: &mut Drawing, tool: Tool, style: Style, from: Point, to: Point) {
    assert!(drawing.begin(Primary, tool, style, from));
    assert_eq!(drawing.release(Primary, to), Some(true));
}

#[test]
fn history_restores_completed_marks_in_order_with_original_geometry_and_style() {
    let mut drawing = Drawing::default();
    assert!(!drawing.undo());
    assert!(!drawing.redo_completed());

    let marker = Style {
        brush: Brush::Marker,
        rgb: [12, 34, 56],
        width: NonZeroU8::new(7).unwrap(),
        ..Style::default()
    };
    let outline = Style {
        rgb: [90, 80, 70],
        ..Style::default()
    };
    complete(&mut drawing, Tool::Freehand, marker, A, B);
    complete(&mut drawing, RECT, outline, B, FOREIGN);
    let first = Mark {
        style: marker,
        geometry: Geometry::Stroke(vec![A, B]),
    };
    let second = Mark {
        style: outline,
        geometry: Geometry::Outline {
            shape: Outline::Rectangle,
            anchor: B,
            end: FOREIGN,
        },
    };

    assert!(drawing.undo());
    assert_eq!(drawing.marks().collect::<Vec<_>>(), [&first]);
    assert!(drawing.undo());
    assert_eq!(drawing.marks().count(), 0);
    assert!(!drawing.undo());
    assert!(drawing.redo_completed());
    assert_eq!(drawing.marks().collect::<Vec<_>>(), [&first]);
    assert!(drawing.redo_completed());
    assert_eq!(drawing.marks().collect::<Vec<_>>(), [&first, &second]);
    assert!(!drawing.redo_completed());
}

#[test]
fn undo_removes_the_live_gesture_before_release_without_undoing_the_previous_mark() {
    let mut drawing = Drawing::default();
    let style = Style::default();
    complete(&mut drawing, Tool::Freehand, style, A, B);
    assert!(drawing.begin(Secondary, RECT, style, B));
    assert!(drawing.drag(FOREIGN));
    assert_eq!(drawing.marks().count(), 2);

    assert!(drawing.undo());
    let expect_only_a = |drawing: &Drawing| {
        let marks: Vec<_> = drawing.marks().collect();
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].geometry, Geometry::Stroke(vec![A, B]));
    };
    expect_only_a(&drawing);
    drawing.finish(); // The OS can report capture loss after the undo.
    assert_eq!(drawing.release(Secondary, FOREIGN), None);
    assert!(!drawing.drag(FOREIGN));
    assert!(!drawing.redo_completed());
    expect_only_a(&drawing);
}

#[test]
fn only_a_new_completed_mark_invalidates_the_redo_branch() {
    let mut drawing = Drawing::default();
    let style = Style::default();
    complete(&mut drawing, Tool::Freehand, style, A, B);
    let outline_style = Style {
        rgb: [5, 17, 34],
        ..style
    };
    complete(&mut drawing, RECT, outline_style, B, A);
    assert!(drawing.undo());

    assert!(drawing.begin(Primary, Tool::Freehand, style, FOREIGN));
    assert!(drawing.undo());
    assert!(drawing.redo_completed());
    assert_eq!(drawing.marks().count(), 2);
    assert_eq!(
        drawing.marks().last().unwrap(),
        &Mark {
            style: outline_style,
            geometry: Geometry::Outline {
                shape: Outline::Rectangle,
                anchor: B,
                end: A,
            },
        }
    );
    assert!(drawing.undo());

    complete(&mut drawing, Tool::Freehand, style, B, FOREIGN);
    assert!(!drawing.redo_completed());
    assert_eq!(drawing.marks().count(), 2);
    assert_eq!(
        drawing.marks().last().unwrap().geometry,
        Geometry::Stroke(vec![B, FOREIGN])
    );
    assert!(drawing.undo());
    assert!(drawing.redo_completed());
    assert_eq!(
        drawing.marks().last().unwrap().geometry,
        Geometry::Stroke(vec![B, FOREIGN])
    );
}

#[test]
fn completing_a_gesture_on_capture_loss_invalidates_the_redo_branch_once() {
    let mut drawing = Drawing::default();
    let style = Style::default();
    complete(&mut drawing, Tool::Freehand, style, A, B);
    complete(&mut drawing, RECT, style, B, A);
    assert!(drawing.undo());
    assert!(drawing.begin(Primary, Tool::Freehand, style, B));
    assert!(drawing.drag(FOREIGN));
    drawing.finish();
    drawing.finish();
    assert_eq!(drawing.release(Primary, A), None);
    assert_eq!(drawing.marks().count(), 2);
    assert!(!drawing.redo_completed());
    assert!(drawing.undo());
    assert_eq!(drawing.marks().count(), 1);
    assert!(drawing.redo_completed());
    assert_eq!(drawing.marks().count(), 2);
    assert_eq!(
        drawing.marks().last().unwrap().geometry,
        Geometry::Stroke(vec![B, FOREIGN])
    );
    assert!(!drawing.redo_completed());
}

#[test]
fn a_new_drawing_session_has_no_prior_history() {
    let mut drawing = Drawing::default();
    complete(&mut drawing, RECT, Style::default(), A, B);
    assert!(drawing.undo());
    drawing = Drawing::default();
    assert_eq!(drawing.marks().count(), 0);
    assert!(!drawing.undo());
    assert!(!drawing.redo_completed());
}

#[test]
fn movement_reports_only_geometry_changes() {
    for tool in [Tool::Freehand, RECT, Tool::Outline(Outline::Ellipse)] {
        let mut drawing = Drawing::default();
        assert!(!drawing.drag(A));
        assert!(drawing.begin(Primary, tool, Style::default(), A));
        assert!(!drawing.drag(A));
        assert!(drawing.drag(B));
        assert!(!drawing.drag(B));
        assert_eq!(drawing.release(Primary, B), Some(false));
        assert!(!drawing.drag(A));
    }
}
