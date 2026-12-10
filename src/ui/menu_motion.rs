//! Timing shared by the anchored GPUI menus (design 3.4-r3).
use std::time::Duration;

pub(super) const ENTER: Duration = Duration::from_millis(167);
pub(crate) const FADE: Duration = Duration::from_millis(83);

pub(super) fn opening(elapsed: Duration, below: bool) -> (f32, f32) {
    let time = progress(elapsed, ENTER);
    // The x component of cubic-bezier(0,0,0,1) is t³; y is 3t²-2t³.
    let t = time.cbrt();
    let eased = t * t * (3. - 2. * t);
    let offset = if below { -50. } else { 50. };
    (offset * (1. - eased), progress(elapsed, FADE))
}

pub(super) fn closing_pose(elapsed: Duration, initial: (f32, f32)) -> (f32, f32) {
    let (offset, alpha) = initial;
    (offset, alpha * (1. - progress(elapsed, FADE)))
}

fn progress(elapsed: Duration, duration: Duration) -> f32 {
    (elapsed.as_secs_f32() / duration.as_secs_f32()).clamp(0., 1.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entrance_reverses_only_the_offset_and_fades_faster_than_it_moves() {
        assert_eq!(opening(Duration::ZERO, true), (-50., 0.));
        assert_eq!(opening(Duration::ZERO, false), (50., 0.));
        let (offset, alpha) = opening(FADE, false);
        assert!(offset > 0. && offset < 25.);
        assert_eq!(alpha, 1.);
        assert_eq!(opening(ENTER, false), (0., 1.));
    }

    #[test]
    fn early_close_holds_the_last_offset_and_fades_from_the_existing_alpha() {
        for below in [true, false] {
            let initial = opening(Duration::from_micros(41_500), below);
            assert_ne!(initial.0, 0.);
            assert_eq!(initial.1, 0.5);
            assert_eq!(closing_pose(Duration::ZERO, initial), initial);
            assert_eq!(closing_pose(Duration::from_micros(41_500), initial), (initial.0, 0.25));
            assert_eq!(closing_pose(FADE, initial), (initial.0, 0.));
            assert_eq!(closing_pose(ENTER, initial), (initial.0, 0.));
        }
    }
}
