//! Private scalar messages to the installation's verified host, not the canvas.
use super::{MARKUP_RETIRING, MARKUP_TRANSITION, STATE, settings_window};
use windows_sys::Win32::UI::WindowsAndMessaging::WM_APP;

// Shared with the x64 uninstaller. A zero or unknown reply never authorizes removal.
pub(super) const REQUEST: u32 = WM_APP + 17;
const READY: isize = 1;
const UNSAVED: isize = 2;
const BUSY: isize = 3;

pub(super) fn request(pid: usize, commit: isize, quit: impl FnOnce()) -> isize {
    if pid != std::process::id() as usize || !matches!(commit, 0 | 1) {
        return 0;
    }
    // Recheck at commit: input can arrive between the all-process probe and exit.
    // No system calls, saves, captures or message dispatch while inspecting the drawing.
    let result = STATE.with_borrow(|s| {
        if s.drawing.has_work() || s.pending_frame.is_some() {
            UNSAVED
        } else if s.screenshot_busy
            || !s.color_dialog.is_null()
            || s.picking
            || settings_window::picker_open()
            || MARKUP_TRANSITION.get()
            || MARKUP_RETIRING.get()
        {
            BUSY
        } else {
            READY
        }
    });
    if commit == 1 && result == READY {
        quit();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Button, Drawing, Point, Tool};

    #[test]
    fn uninstall_declines_live_finished_and_redoable_marks_without_reset() {
        let pid = std::process::id() as usize;
        let decline = || panic!("must not close or retire the current session");
        for folder in [None, Some("unavailable".into())] {
            STATE.with_borrow_mut(|s| {
                s.draft_folder = folder;
                s.active = true;
            });
            assert_eq!(request(pid, 0, decline), READY);
            STATE.with_borrow_mut(|s| {
                assert!(s.drawing.begin(
                    Button::Primary,
                    Tool::Freehand,
                    s.style,
                    Point { x: 2, y: 4 }
                ));
                assert!(s.drawing.drag(Point { x: 32, y: 48 }));
            });
            assert_eq!(request(pid, 1, decline), UNSAVED);
            let first = STATE.with_borrow_mut(|s| {
                assert!(s.drawing.has_gesture());
                s.drawing.finish();
                s.drawing.marks().next().unwrap().clone()
            });
            for phase in [0, 1] {
                assert_eq!(request(pid, phase, decline), UNSAVED);
            }
            STATE.with_borrow_mut(|s| {
                assert!(s.active && s.pending_frame.is_none());
                assert!(s.drawing.begin(
                    Button::Primary,
                    Tool::Freehand,
                    s.style,
                    Point { x: 8, y: 9 }
                ));
                s.drawing.finish();
                assert!(s.drawing.undo());
                assert!(s.drawing.marks().eq([&first]));
                assert!(s.drawing.undo());
            });
            assert_eq!(request(pid, 1, decline), UNSAVED);
            STATE.with_borrow_mut(|s| {
                assert!(s.drawing.redo_completed());
                assert!(s.drawing.marks().eq([&first]));
                s.drawing = Drawing::default();
                s.active = false;
                s.draft_folder = None;
            });
        }
    }

    #[test]
    fn uninstall_preserves_failed_save_until_explicit_retry() {
        use super::super::{attempt_draft, paint::Frame};
        let pid = std::process::id() as usize;
        let point = Point { x: 3, y: 7 };
        STATE.with_borrow_mut(|s| {
            s.active = true;
            s.draft_folder = Some("unavailable".into());
            assert!(
                s.drawing
                    .begin(Button::Primary, Tool::Freehand, s.style, point)
            );
            s.drawing.finish();
        });
        assert!(
            attempt_draft(
                || Ok(Frame {
                    width: 1,
                    height: 1,
                    pixels: vec![0xabcdef]
                }),
                |_, _| Err(std::io::ErrorKind::PermissionDenied.into()),
            )
            .is_err()
        );
        assert_eq!(request(pid, 1, || panic!("pending save")), UNSAVED);
        attempt_draft(
            || panic!("lost cached frame"),
            |_, frame| {
                assert_eq!(frame.pixels, [0xabcdef]);
                Ok(())
            },
        )
        .unwrap();
        // A successful write alone does not retire a session. Model its normal end.
        STATE.with_borrow_mut(|s| {
            assert!(s.active && s.drawing.has_work() && s.pending_frame.is_none());
            s.active = false;
            s.drawing = Drawing::default();
            s.draft_folder = None;
        });
        let mut exited = false;
        assert_eq!(request(pid, 1, || exited = true), READY);
        assert!(exited);
    }

    #[test]
    fn uninstall_requires_current_pid_idle_session_and_explicit_commit() {
        let pid = std::process::id() as usize;
        let decline = || panic!("unexpected exit");
        assert_eq!(request(pid + 1, 1, decline), 0);
        assert_eq!(request(pid, 2, decline), 0);
        STATE.with_borrow_mut(|s| s.screenshot_busy = true);
        assert_eq!(request(pid, 1, decline), BUSY);
        STATE.with_borrow_mut(|s| s.screenshot_busy = false);
        for active in [false, true] {
            STATE.with_borrow_mut(|s| s.active = active);
            assert_eq!(request(pid, 0, decline), READY);
            let mut exits = 0;
            assert_eq!(request(pid, 1, || exits += 1), READY);
            assert_eq!(exits, 1);
        }
        STATE.with_borrow_mut(|s| s.active = false);
    }
}
