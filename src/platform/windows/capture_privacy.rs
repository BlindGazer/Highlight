//! System screenshot visibility for Highlight's own markup controls.
use std::{cell::RefCell, io};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{IsWindowVisible, SetWindowDisplayAffinity, ShowWindow, SW_HIDE,
            WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_NCDESTROY}},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CaptureControl { Markup, Settings, Tray }

#[derive(Clone, Copy)]
struct TrackedControl {
    hwnd: HWND,
    role: CaptureControl,
    affinity: u32,
}

thread_local! {
    static CONTROLS: RefCell<Vec<TrackedControl>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "system" fn forget_control(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, id: usize, _: usize) -> LRESULT {
    // SAFETY: This subclass is installed on the owning thread before show.
    unsafe {
        if msg == WM_NCDESTROY {
            forget_window(hwnd);
            RemoveWindowSubclass(hwnd, Some(forget_control), id);
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

fn set_affinity(hwnd: HWND, affinity: u32) -> io::Result<()> {
    // SAFETY: callers pass a live top-level window on its owning GUI thread.
    if unsafe { SetWindowDisplayAffinity(hwnd, affinity) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn forget_window(hwnd: HWND) {
    CONTROLS.with_borrow_mut(|items| items.retain(|item| item.hwnd != hwnd));
}

pub(super) fn apply_control(hwnd: HWND, role: CaptureControl, affinity: u32) -> io::Result<()> {
    apply_control_with(hwnd, role, affinity, |hwnd| {
        // SAFETY: callers hold a live GUI-thread window; this ID is local to our callback.
        if unsafe { SetWindowSubclass(hwnd, Some(forget_control), 1, 0) } == 0 {
            return Err(io::Error::other("Could not track screenshot visibility for window"));
        }
        Ok(())
    }, set_affinity)
}

fn apply_control_with(
    hwnd: HWND, role: CaptureControl, affinity: u32,
    track_lifetime: impl FnOnce(HWND) -> io::Result<()>,
    set: impl FnOnce(HWND, u32) -> io::Result<()>,
) -> io::Result<()> {
    // A fading menu remains registered independently of its UIA/focus lifetime.
    track_lifetime(hwnd)?;
    set(hwnd, affinity)?;
    CONTROLS.with_borrow_mut(|items| {
        let control = TrackedControl { hwnd, role, affinity };
        if let Some(old) = items.iter_mut().find(|item| item.hwnd == hwnd) {
            *old = control;
        } else {
            items.push(control);
        }
    });
    Ok(())
}

// A tray popup can outlive either edge of markup mode, including its exit
// animation. The affinity change must not rely on a focus-loss callback.
pub(super) fn refresh_tray_for_markup_mode() {
    let (desired, uncertain) = super::STATE.with_borrow(|s| {
        (s.capture_privacy.tray_popup_affinity(s.active), s.capture_privacy.uncertain)
    });
    let controls = CONTROLS.with_borrow(Clone::clone);
    let live_tray = |hwnd| CONTROLS.with_borrow(|items| {
        items.iter().any(|item| item.hwnd == hwnd && item.role == CaptureControl::Tray)
    });
    let failed = refresh_tray_controls(&controls, desired, uncertain, |hwnd, affinity| {
        // A preceding hide can synchronously retire other windows.
        if !live_tray(hwnd) { return Ok(()); }
        let result = set_affinity(hwnd, affinity);
        if result.is_ok() {
            CONTROLS.with_borrow_mut(|live| {
                if let Some(item) = live.iter_mut().find(|item| item.hwnd == hwnd) {
                    item.affinity = affinity;
                }
            });
        }
        result
    }, |hwnd| {
        // SAFETY: The tray HWND is tracked on this GUI thread. No registry or
        // app-state borrow spans the call, which may deliver window messages.
        if !live_tray(hwnd) { return true; }
        unsafe { ShowWindow(hwnd, SW_HIDE); }
        !live_tray(hwnd) || unsafe { IsWindowVisible(hwnd) == 0 }
    });
    if failed {
        super::STATE.with_borrow_mut(|s| s.capture_privacy.uncertain = true);
        eprintln!("Could not reconcile tray capture visibility on markup mode change");
    }
}

fn refresh_tray_controls(
    controls: &[TrackedControl], desired: u32, uncertain: bool,
    mut set: impl FnMut(HWND, u32) -> io::Result<()>,
    mut hide: impl FnMut(HWND) -> bool,
) -> bool {
    let mut failed = false;
    for item in controls {
        if item.role == CaptureControl::Tray && (uncertain || item.affinity != desired)
            && set(item.hwnd, desired).is_err()
        {
            // Exclusion is the required fallback when leaving markup. A
            // failed inclusion leaves the previously excluded menu private.
            failed |= desired != WDA_EXCLUDEFROMCAPTURE || !hide(item.hwnd);
        }
    }
    failed
}

// Called only on the GUI thread, outside callbacks holding the app state.
pub(super) fn set_controls_in_screenshots(include: bool) -> io::Result<()> {
    change_policy(include, set_affinity)
}

#[cfg(test)]
pub(super) fn change_policy_for_test(include: bool, set: impl FnMut(HWND, u32) -> io::Result<()>) -> io::Result<()> {
    change_policy(include, set)
}

fn change_policy(include: bool, set: impl FnMut(HWND, u32) -> io::Result<()>) -> io::Result<()> {
    let (mut policy, active) = super::STATE.with_borrow(|s| (s.capture_privacy, s.active));
    let mut controls = CONTROLS.with_borrow(Clone::clone);
    let result = policy.apply_change(include, active, &mut controls, set);
    if result.is_ok() {
        CONTROLS.with_borrow_mut(|live| {
            for item in live {
                if let Some(updated) = controls.iter().find(|control| control.hwnd == item.hwnd) {
                    item.affinity = updated.affinity;
                }
            }
        });
    }
    super::STATE.with_borrow_mut(|s| s.capture_privacy = policy);
    result
}

#[derive(Clone, Copy, Default)]
pub(super) struct CapturePrivacy {
    include_controls: bool,
    // If restoring a partially applied change failed, the ordinary draft
    // route cannot assume that all visible controls are excluded by Windows.
    uncertain: bool,
}

impl CapturePrivacy {
    #[cfg(test)]
    pub(super) fn including_controls_for_test() -> Self {
        Self { include_controls: true, uncertain: false }
    }

    pub(super) fn setting_state(&self) -> (bool, bool) {
        (self.include_controls, self.uncertain)
    }

    pub(super) fn draft_needs_cloaking(&self) -> bool {
        self.include_controls || self.uncertain
    }

    fn affinity(&self, role: CaptureControl, markup_active: bool) -> u32 {
        match role {
            CaptureControl::Markup => self.markup_controls_affinity(),
            CaptureControl::Settings => self.settings_affinity(markup_active),
            CaptureControl::Tray => self.tray_popup_affinity(markup_active),
        }
    }

    fn apply_change(
        &mut self,
        include: bool,
        markup_active: bool,
        controls: &mut [TrackedControl],
        mut set: impl FnMut(HWND, u32) -> io::Result<()>,
    ) -> io::Result<()> {
        let next = Self { include_controls: include, uncertain: false };
        let mut attempted = Vec::new();
        for &TrackedControl { hwnd, role, affinity: old } in controls.iter() {
            let new = next.affinity(role, markup_active);
            if old == new && !self.uncertain { continue; }
            attempted.push((hwnd, old));
            if let Err(error) = set(hwnd, new) {
                for (hwnd, old) in attempted.into_iter().rev() {
                    self.uncertain |= set(hwnd, old).is_err();
                }
                return Err(error);
            }
        }
        for control in controls {
            control.affinity = next.affinity(control.role, markup_active);
        }
        *self = next;
        Ok(())
    }

    pub(super) fn markup_controls_affinity(&self) -> u32 {
        if self.include_controls { WDA_NONE } else { WDA_EXCLUDEFROMCAPTURE }
    }

    pub(super) fn settings_affinity(&self, markup_active: bool) -> u32 {
        if markup_active { self.markup_controls_affinity() } else { WDA_NONE }
    }

    pub(super) fn tray_popup_affinity(&self, markup_active: bool) -> u32 {
        if markup_active { self.markup_controls_affinity() } else { WDA_EXCLUDEFROMCAPTURE }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracked(id: usize, role: CaptureControl, affinity: u32) -> TrackedControl {
        TrackedControl { hwnd: id as HWND, role, affinity }
    }

    #[test]
    fn screenshot_policy_updates_existing_and_new_controls_without_restart() {
        use CaptureControl::*;
        let off = WDA_EXCLUDEFROMCAPTURE;
        let on = WDA_NONE;
        super::super::STATE.with_borrow_mut(|s| s.active = true);
        let policy = || super::super::STATE.with_borrow(|s| s.capture_privacy);
        let mut requests = Vec::new();
        let open = |id: usize, role, expected, requests: &mut Vec<(usize, u32)>| {
            let affinity = policy().affinity(role, true);
            assert_eq!(affinity, expected);
            apply_control_with(id as HWND, role, affinity, |hwnd| {
                assert_eq!(hwnd as usize, id);
                Ok(())
            }, |hwnd, value| {
                requests.push((hwnd as usize, value));
                Ok(())
            }).unwrap();
        };
        for (id, role) in [(1, Markup), (2, Settings), (3, Tray)] {
            open(id, role, off, &mut requests);
        }
        fn draft_layer(policy: &CapturePrivacy) -> &'static str {
            super::super::draft_capture::capture_for_policy(
                policy.draft_needs_cloaking(), || Ok("ordinary"), || Ok("cloak controls"),
            ).unwrap()
        }
        assert_eq!(draft_layer(&policy()), "ordinary");
        let change = |include, requests: &mut Vec<(usize, u32)>| {
            change_policy(include, |hwnd, affinity| {
                requests.push((hwnd as usize, affinity));
                Ok(())
            }).unwrap();
        };
        change(true, &mut requests);
        assert_eq!(draft_layer(&policy()), "cloak controls");
        for (id, role) in [(4, Markup), (5, Settings), (6, Tray)] {
            open(id, role, on, &mut requests);
        }
        forget_window(3usize as HWND);
        change(false, &mut requests);
        assert_eq!(draft_layer(&policy()), "ordinary");
        for (id, role) in [(3, Markup), (7, Settings), (8, Tray)] {
            open(id, role, off, &mut requests);
        }
        assert_eq!(requests, (1..=3).zip([off; 3]).chain((1..=6).zip([on; 6]))
            .chain([1, 2, 4, 5, 6, 3, 7, 8].into_iter().zip([off; 8])).collect::<Vec<_>>());
        CONTROLS.with_borrow_mut(Vec::clear);
        super::super::STATE.with_borrow_mut(|s| s.active = false);
    }

    #[test]
    fn screenshot_policy_tracks_only_successful_opening_requests_and_updates_once() {
        let hwnd = 1usize as HWND;
        let failed = || Err(io::Error::other("injected opening failure"));
        assert!(apply_control_with(hwnd, CaptureControl::Markup, WDA_NONE,
            |_| failed(), |_, _| panic!("affinity before lifetime tracking")).is_err());
        assert!(apply_control_with(hwnd, CaptureControl::Markup, WDA_NONE,
            |_| Ok(()), |_, _| failed()).is_err());
        CONTROLS.with_borrow(|items| assert!(items.is_empty()));

        for role in [CaptureControl::Markup, CaptureControl::Tray] {
            apply_control_with(hwnd, role, WDA_EXCLUDEFROMCAPTURE, |_| Ok(()), |_, _| Ok(())).unwrap();
        }
        CONTROLS.with_borrow(|items| {
            assert_eq!(items.len(), 1);
            assert!(items[0].role == CaptureControl::Tray);
            assert_eq!(items[0].affinity, WDA_EXCLUDEFROMCAPTURE);
        });
        assert!(apply_control_with(hwnd, CaptureControl::Markup, WDA_NONE,
            |_| Ok(()), |_, _| failed()).is_err());
        CONTROLS.with_borrow(|items| {
            assert_eq!(items.len(), 1);
            assert!(items[0].role == CaptureControl::Tray);
            assert_eq!(items[0].affinity, WDA_EXCLUDEFROMCAPTURE);
        });
        forget_window(hwnd);
        forget_window(hwnd);
        CONTROLS.with_borrow(|items| assert!(items.is_empty()));
    }

    #[test]
    fn screenshot_policy_reconciles_open_and_fading_trays_on_markup_edges() {
        let on = WDA_NONE;
        let off = WDA_EXCLUDEFROMCAPTURE;
        let policy = CapturePrivacy::including_controls_for_test();
        for (active, previous, desired) in [(true, off, on), (false, on, off)] {
            let windows = [tracked(1, CaptureControl::Tray, previous),
                tracked(2, CaptureControl::Tray, previous), tracked(3, CaptureControl::Markup, previous),
                tracked(4, CaptureControl::Settings, previous), tracked(5, CaptureControl::Tray, desired)];
            let mut calls = Vec::new();
            assert!(!refresh_tray_controls(&windows, policy.tray_popup_affinity(active), false, |hwnd, affinity| {
                calls.push((hwnd as usize, affinity));
                Ok(())
            }, |_| panic!("successful changes must not hide menus")));
            assert_eq!(calls, [(1, desired), (2, desired)]);
        }
    }

    #[test]
    fn screenshot_policy_hides_tray_when_exclusion_request_fails() {
        let windows = [tracked(1, CaptureControl::Tray, WDA_NONE), tracked(2, CaptureControl::Tray, WDA_NONE)];
        for hidden in [true, false] {
            let mut hides = Vec::new();
            let failed = refresh_tray_controls(&windows, WDA_EXCLUDEFROMCAPTURE, false, |hwnd, affinity| {
                assert_eq!(affinity, WDA_EXCLUDEFROMCAPTURE);
                if hwnd as usize == 1 { Err(io::Error::other("injected")) } else { Ok(()) }
            }, |hwnd| { hides.push(hwnd as usize); hidden });
            assert_eq!(hides, [1]);
            assert_eq!(failed, !hidden);
        }
    }

    #[test]
    fn screenshot_policy_does_not_change_ordinary_settings_or_tray() {
        let mut policy = CapturePrivacy::default();
        let mut controls = [tracked(1, CaptureControl::Settings, WDA_NONE),
            tracked(2, CaptureControl::Tray, WDA_EXCLUDEFROMCAPTURE)];
        policy.apply_change(true, false, &mut controls, |_, _| panic!("unnecessary affinity request")).unwrap();
        policy.apply_change(false, false, &mut controls, |_, _| panic!("unnecessary affinity request")).unwrap();
    }

    #[test]
    fn screenshot_policy_does_not_publish_a_partially_applied_change() {
        let mut policy = CapturePrivacy::default();
        let off = WDA_EXCLUDEFROMCAPTURE;
        let on = WDA_NONE;
        let mut controls = [tracked(1, CaptureControl::Markup, off), tracked(2, CaptureControl::Tray, off),
            tracked(3, CaptureControl::Settings, off)];
        let mut calls = Vec::new();
        let result = policy.apply_change(true, true, &mut controls, |hwnd, affinity| {
            calls.push((hwnd as usize, affinity));
            if calls.len() == 2 { Err(io::Error::other("injected")) } else { Ok(()) }
        });
        assert!(result.is_err());
        assert_eq!(calls, [(1, on), (2, on), (2, off), (1, off)]);
        assert!(controls.iter().all(|item| item.affinity == off));
        assert_eq!(policy.markup_controls_affinity(), off);
        assert!(!policy.draft_needs_cloaking());
    }

    #[test]
    fn screenshot_policy_rolls_back_to_last_applied_values_and_protects_drafts_on_failure() {
        let mut policy = CapturePrivacy::default();
        let mut controls = [tracked(1, CaptureControl::Settings, WDA_NONE),
            tracked(2, CaptureControl::Markup, WDA_EXCLUDEFROMCAPTURE),
            tracked(3, CaptureControl::Markup, WDA_EXCLUDEFROMCAPTURE)];
        let mut calls = Vec::new();
        let result = policy.apply_change(false, true, &mut controls, |hwnd, affinity| {
            calls.push((hwnd as usize, affinity));
            if calls.len() <= 2 { Err(io::Error::other("injected")) } else { Ok(()) }
        });
        assert!(result.is_err());
        assert_eq!(calls, [(1, WDA_EXCLUDEFROMCAPTURE), (1, WDA_NONE)]);
        assert_eq!(controls[0].affinity, WDA_NONE);
        assert!(policy.draft_needs_cloaking());
        calls.clear();
        policy.apply_change(false, true, &mut controls, |hwnd, affinity| {
            calls.push((hwnd as usize, affinity));
            Ok(())
        }).unwrap();
        assert_eq!(calls, [(1, WDA_EXCLUDEFROMCAPTURE), (2, WDA_EXCLUDEFROMCAPTURE), (3, WDA_EXCLUDEFROMCAPTURE)]);
        assert!(!policy.draft_needs_cloaking());
    }

    #[test]
    fn markup_controls_are_excluded_by_default() {
        let privacy = CapturePrivacy::default();
        assert_eq!(privacy.markup_controls_affinity(), WDA_EXCLUDEFROMCAPTURE);
        assert_eq!(privacy.settings_affinity(true), WDA_EXCLUDEFROMCAPTURE);
        assert_eq!(privacy.settings_affinity(false), WDA_NONE);
    }

    #[test]
    fn tray_popup_inclusion_requires_diagnostics_and_active_markup() {
        let ordinary = CapturePrivacy::default();
        let diagnostic = CapturePrivacy::including_controls_for_test();
        assert_eq!(ordinary.tray_popup_affinity(false), WDA_EXCLUDEFROMCAPTURE);
        assert_eq!(ordinary.tray_popup_affinity(true), WDA_EXCLUDEFROMCAPTURE);
        assert_eq!(diagnostic.tray_popup_affinity(false), WDA_EXCLUDEFROMCAPTURE);
        assert_eq!(diagnostic.tray_popup_affinity(true), WDA_NONE);
    }

    #[test]
    fn diagnostics_include_markup_controls_without_changing_ordinary_settings() {
        let privacy = CapturePrivacy::including_controls_for_test();
        assert_eq!(privacy.markup_controls_affinity(), WDA_NONE);
        assert_eq!(privacy.settings_affinity(true), WDA_NONE);
        assert_eq!(privacy.settings_affinity(false), WDA_NONE);
    }
}
