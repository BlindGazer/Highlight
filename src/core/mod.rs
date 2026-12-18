mod ink;

pub use ink::InkSelection;
use std::num::NonZeroU8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brush {
    Pen,
    Marker,
}

impl Brush {
    pub fn opacity(self) -> u8 {
        match self {
            Self::Pen => 255,
            Self::Marker => 107, // r3: 42% of 255, rounded to the nearest byte
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShapeContour {
    #[default]
    Dashed,
    Solid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShapeFill {
    #[default]
    Translucent,
    Solid,
    None,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShapeStyle {
    pub contour: ShapeContour,
    pub fill: ShapeFill,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    pub brush: Brush,
    pub rgb: [u8; 3],
    pub width: NonZeroU8,
    /// Used only for geometric figures, never for freehand strokes.
    pub shape: ShapeStyle,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            brush: Brush::Pen,
            rgb: [237, 64, 64],
            width: NonZeroU8::new(4).unwrap(),
            shape: ShapeStyle::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outline {
    Rectangle,
    Ellipse,
}

#[derive(Clone, Copy, Debug)]
pub enum Tool {
    Freehand,
    Outline(Outline),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Geometry {
    Stroke(Vec<Point>),
    Outline {
        shape: Outline,
        anchor: Point,
        end: Point,
    },
}

/// Inclusive opposite corners, independent of the drag direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub min: Point,
    pub max: Point,
}

impl Bounds {
    pub fn between(a: Point, b: Point) -> Self {
        Self {
            min: Point {
                x: a.x.min(b.x),
                y: a.y.min(b.y),
            },
            max: Point {
                x: a.x.max(b.x),
                y: a.y.max(b.y),
            },
        }
    }
}

/// Keep the larger pointer displacement, growing toward the pointer in each axis.
/// Clamp both axes together so the result remains square even at coordinate limits.
fn square_corner(anchor: Point, pointer: Point) -> Point {
    let x = i64::from(anchor.x);
    let y = i64::from(anchor.y);
    let dx = i64::from(pointer.x) - x;
    let dy = i64::from(pointer.y) - y;
    let room = |origin, delta| {
        if delta < 0 {
            origin - i64::from(i32::MIN)
        } else {
            i64::from(i32::MAX) - origin
        }
    };
    let side = dx.abs().max(dy.abs()).min(room(x, dx)).min(room(y, dy));
    Point {
        x: (x + if dx < 0 { -side } else { side }) as i32,
        y: (y + if dy < 0 { -side } else { side }) as i32,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    pub style: Style,
    pub geometry: Geometry,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Primary,
    Secondary,
}

struct Gesture {
    owner: Button,
    mark: Mark,
    pointer: Point,
}

#[derive(Default)]
pub struct Drawing {
    finished: Vec<Mark>,
    undone: Vec<Mark>,
    active: Option<Gesture>,
}

impl Drawing {
    /// Closing would also discard completed marks that can still be redone.
    pub fn has_work(&self) -> bool {
        self.active.is_some() || !self.finished.is_empty() || !self.undone.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn history_counts(&self) -> (usize, usize, bool) {
        (self.finished.len(), self.undone.len(), self.active.is_some())
    }

    pub fn begin(&mut self, owner: Button, tool: Tool, style: Style, point: Point) -> bool {
        if self.active.is_some() {
            return false;
        }
        let geometry = match tool {
            Tool::Freehand => Geometry::Stroke(vec![point]),
            Tool::Outline(shape) => Geometry::Outline {
                shape,
                anchor: point,
                end: point,
            },
        };
        self.active = Some(Gesture {
            owner,
            mark: Mark { style, geometry },
            pointer: point,
        });
        true
    }

    pub fn drag(&mut self, point: Point) -> bool {
        self.drag_with_aspect(point, false)
    }

    /// The equal-side constraint applies only to figures, not strokes.
    pub fn drag_with_aspect(&mut self, point: Point, equal_sides: bool) -> bool {
        let Some(gesture) = &mut self.active else {
            return false;
        };
        gesture.pointer = point;
        match &mut gesture.mark.geometry {
            Geometry::Stroke(points) if points.last() != Some(&point) => points.push(point),
            Geometry::Outline { anchor, end, .. } => {
                let next = if equal_sides {
                    square_corner(*anchor, point)
                } else {
                    point
                };
                if *end == next {
                    return false;
                }
                *end = next;
            }
            _ => return false,
        }
        true
    }

    /// Recompute a live figure from its last pointer position, not its adjusted corner.
    pub fn update_aspect(&mut self, equal_sides: bool) -> bool {
        let Some(gesture) = &self.active else {
            return false;
        };
        if !matches!(gesture.mark.geometry, Geometry::Outline { .. }) {
            return false;
        }
        self.drag_with_aspect(gesture.pointer, equal_sides)
    }

    /// Returns None for a foreign release, or whether the final point changed.
    pub fn release(&mut self, button: Button, point: Point) -> Option<bool> {
        self.release_with_aspect(button, point, false)
    }

    /// Commit the final corner using the modifier state at button release.
    pub fn release_with_aspect(
        &mut self,
        button: Button,
        point: Point,
        equal_sides: bool,
    ) -> Option<bool> {
        if self.active.as_ref()?.owner != button {
            return None;
        }
        let changed = self.drag_with_aspect(point, equal_sides);
        self.finish();
        Some(changed)
    }

    pub fn finish(&mut self) {
        if let Some(gesture) = self.active.take() {
            self.finished.push(gesture.mark);
            self.undone.clear();
        }
    }

    pub fn has_gesture(&self) -> bool {
        self.active.is_some()
    }

    /// Discard the current gesture, or move the most recent completed mark to redo.
    pub fn undo(&mut self) -> bool {
        if self.active.take().is_some() {
            return true;
        }
        let Some(mark) = self.finished.pop() else {
            return false;
        };
        self.undone.push(mark);
        true
    }

    /// Restore a completed mark when there is no in-progress gesture.
    /// The UI is responsible for deciding how to handle redo input during a gesture.
    pub fn redo_completed(&mut self) -> bool {
        if self.active.is_some() {
            return false;
        }
        let Some(mark) = self.undone.pop() else {
            return false;
        };
        self.finished.push(mark);
        true
    }

    pub fn marks(&self) -> impl Iterator<Item = &Mark> {
        self.finished
            .iter()
            .chain(self.active.iter().map(|gesture| &gesture.mark))
    }
}

#[cfg(test)]
mod tests;
