#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Point {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    Stroke(Vec<Point>),
    Frame { from: Point, to: Point },
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Gesture {
    Stroke,
    Frame,
}

#[derive(Default)]
pub(crate) struct Drawing {
    finished: Vec<Mark>,
    active: Option<Mark>,
}

impl Drawing {
    pub fn begin(&mut self, gesture: Gesture, point: Point) -> bool {
        if self.active.is_some() {
            return false;
        }
        self.active = Some(match gesture {
            Gesture::Stroke => Mark::Stroke(vec![point]),
            Gesture::Frame => Mark::Frame {
                from: point,
                to: point,
            },
        });
        true
    }

    pub fn drag(&mut self, point: Point) -> bool {
        match &mut self.active {
            Some(Mark::Stroke(points)) if points.last() != Some(&point) => points.push(point),
            Some(Mark::Frame { to, .. }) if *to != point => *to = point,
            _ => return false,
        }
        true
    }

    /// Returns None for a foreign release, or whether the final point changed.
    pub fn release(&mut self, gesture: Gesture, point: Point) -> Option<bool> {
        match (&self.active, gesture) {
            (Some(Mark::Stroke(_)), Gesture::Stroke)
            | (Some(Mark::Frame { .. }), Gesture::Frame) => {
                let changed = self.drag(point);
                self.finish();
                Some(changed)
            }
            _ => None,
        }
    }

    pub fn finish(&mut self) {
        if let Some(mark) = self.active.take() {
            self.finished.push(mark);
        }
    }

    pub fn marks(&self) -> impl Iterator<Item = &Mark> {
        self.finished.iter().chain(&self.active)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_button_owns_the_gesture_in_both_orders() {
        use Gesture::{Frame, Stroke};

        let start = Point { x: 1, y: 2 };
        let end = Point { x: 8, y: 9 };
        let foreign = Point { x: 20, y: 30 };
        for (owner, other, expected) in [
            (Stroke, Frame, Mark::Stroke(vec![start, end])),
            (
                Frame,
                Stroke,
                Mark::Frame {
                    from: start,
                    to: end,
                },
            ),
        ] {
            let mut drawing = Drawing::default();
            assert!(drawing.begin(owner, start));
            assert!(!drawing.begin(other, foreign));
            assert_eq!(drawing.release(other, foreign), None);
            assert!(drawing.drag(end));
            assert_eq!(drawing.release(owner, end), Some(false));
            assert!(!drawing.drag(foreign));
            assert_eq!(drawing.marks().collect::<Vec<_>>(), [&expected]);
        }
    }

    #[test]
    fn capture_loss_finishes_once_and_ignores_stale_release() {
        use Gesture::{Frame, Stroke};

        let start = Point { x: 1, y: 2 };
        let end = Point { x: 8, y: 9 };
        let mut drawing = Drawing::default();
        assert!(drawing.begin(Stroke, start));
        assert!(drawing.drag(end));
        drawing.finish();
        drawing.finish();
        assert_eq!(drawing.release(Stroke, start), None);
        assert!(!drawing.drag(start));
        assert!(drawing.begin(Frame, end));
        assert_eq!(drawing.release(Frame, start), Some(true));
        assert_eq!(
            drawing.marks().collect::<Vec<_>>(),
            [
                &Mark::Stroke(vec![start, end]),
                &Mark::Frame {
                    from: end,
                    to: start
                },
            ]
        );
    }

    #[test]
    fn movement_reports_only_geometry_changes() {
        let start = Point { x: 1, y: 2 };
        let end = Point { x: 3, y: 4 };
        for gesture in [Gesture::Stroke, Gesture::Frame] {
            let mut drawing = Drawing::default();
            assert!(!drawing.drag(start));
            assert!(drawing.begin(gesture, start));
            assert!(!drawing.drag(start));
            assert!(drawing.drag(end));
            assert!(!drawing.drag(end));
            assert_eq!(drawing.release(gesture, end), Some(false));
            assert!(!drawing.drag(start));
        }
    }

    #[test]
    fn stroke_and_frame_use_independent_geometry() {
        let start = Point { x: 10, y: 10 };
        let end = Point { x: 4, y: 3 };
        let mut drawing = Drawing::default();
        assert!(drawing.begin(Gesture::Stroke, start));
        assert!(!drawing.drag(start));
        assert!(drawing.drag(end));
        assert_eq!(drawing.release(Gesture::Stroke, end), Some(false));
        assert!(drawing.begin(Gesture::Frame, end));
        assert!(drawing.drag(start));
        assert_eq!(
            drawing.marks().collect::<Vec<_>>(),
            [
                &Mark::Stroke(vec![start, end]),
                &Mark::Frame {
                    from: end,
                    to: start
                }
            ]
        );
    }
}
