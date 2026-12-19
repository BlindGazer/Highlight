use super::*;
use std::cell::{Cell, RefCell};

#[derive(Debug, PartialEq, Eq)]
enum Event {
    Set(usize, bool),
    Flush,
    Read,
}

struct Window {
    owned: bool,
    visible: bool,
    cloaked: bool,
}

struct Fake {
    windows: RefCell<[Window; 8]>,
    events: RefCell<Vec<Event>>,
    fail_hide: Cell<Option<usize>>,
    fail_restore_once: Cell<Option<usize>>,
    ignore_hide: Cell<Option<usize>>,
    ignore_restore_once: Cell<Option<usize>>,
    shell_cloaked: Cell<Option<usize>>,
    fail_flush_once: Cell<bool>,
    inherited_owner: Cell<Option<(usize, usize)>>,
}

fn hwnd(id: usize) -> HWND {
    id as HWND
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            windows: RefCell::new(std::array::from_fn(|i| Window {
                owned: i != 5,
                visible: i != 4,
                cloaked: i == 3,
            })),
            events: RefCell::default(),
            fail_hide: Cell::new(None),
            fail_restore_once: Cell::new(None),
            ignore_hide: Cell::new(None),
            ignore_restore_once: Cell::new(None),
            shell_cloaked: Cell::new(None),
            fail_flush_once: Cell::new(false),
            inherited_owner: Cell::new(None),
        }
    }
}

impl Fake {
    fn read(&self) -> io::Result<u32> {
        self.events.borrow_mut().push(Event::Read);
        // 1/2 are controls, 3 was already cloaked, 4 was already hidden,
        // and 6/7 are the scene layers that must stay visible.
        assert!(!self.cloaked(hwnd(6))?);
        assert!(!self.cloaked(hwnd(7))?);
        assert!(self.cloaked(hwnd(1))?);
        assert!(self.cloaked(hwnd(2))?);
        assert!(self.cloaked(hwnd(3))?);
        assert!(!self.visible(hwnd(4)));
        Ok(0x123456)
    }

    fn assert_original(&self) {
        for (i, window) in self.windows.borrow().iter().enumerate() {
            assert_eq!(window.cloaked, i == 3, "window {i}");
            assert_eq!(window.visible, i != 4, "window {i}");
        }
    }
}

impl CloakOps for Fake {
    fn owned(&self, hwnd: HWND) -> bool {
        self.windows.borrow()[hwnd as usize].owned
    }

    fn visible(&self, hwnd: HWND) -> bool {
        self.windows.borrow()[hwnd as usize].visible
    }

    fn cloak_flags(&self, hwnd: HWND) -> io::Result<u32> {
        let id = hwnd as usize;
        let windows = self.windows.borrow();
        let mut flags = if windows[id].cloaked { DWM_CLOAKED_APP } else { 0 };
        if self.inherited_owner.get().is_some_and(|(child, owner)| {
            child == id && windows[owner].cloaked
        }) {
            flags |= 4;
        }
        if self.shell_cloaked.get() == Some(id) {
            flags |= 2;
        }
        Ok(flags)
    }

    fn set(&self, hwnd: HWND, enabled: bool) -> io::Result<()> {
        let id = hwnd as usize;
        self.events.borrow_mut().push(Event::Set(id, enabled));
        if enabled && self.fail_hide.get() == Some(id) {
            return Err(io::Error::other("hide failed"));
        }
        if !enabled && self.fail_restore_once.get() == Some(id) {
            self.fail_restore_once.set(None);
            return Err(io::Error::other("restore failed"));
        }
        if !enabled && self.ignore_restore_once.get() == Some(id) {
            self.ignore_restore_once.set(None);
            return Ok(());
        }
        if !(enabled && self.ignore_hide.get() == Some(id)) {
            self.windows.borrow_mut()[id].cloaked = enabled;
        }
        Ok(())
    }

    fn flush(&self) -> io::Result<()> {
        self.events.borrow_mut().push(Event::Flush);
        if self.fail_flush_once.replace(false) {
            Err(io::Error::other("flush failed"))
        } else {
            Ok(())
        }
    }
}

#[test]
fn window_cloak_excludes_only_visible_selected_controls_then_restores() {
    use Event::*;
    let fake = Fake::default();
    let controls = [hwnd(1), hwnd(2), hwnd(1), hwnd(3), hwnd(4), hwnd(0)];
    assert_eq!(temporarily_cloak(&fake, &controls, &[hwnd(6), hwnd(7)], || fake.read()).unwrap(), 0x123456);
    assert_eq!(*fake.events.borrow(), [Set(1, true), Set(2, true), Flush, Read, Set(2, false), Set(1, false), Flush]);
    fake.assert_original();
}

#[test]
fn window_cloak_rejects_direct_or_preexisting_loss_of_required_layer() {
    for required in [hwnd(0), hwnd(1), hwnd(3), hwnd(4), hwnd(5)] {
        let fake = Fake::default();
        assert!(temporarily_cloak(&fake, &[hwnd(1), hwnd(2)], &[required], || -> io::Result<()> {
            panic!("must not read when a required layer is unavailable or selected for hiding")
        }).is_err());
        assert!(fake.events.borrow().is_empty());
        fake.assert_original();
    }
}

#[test]
fn window_cloak_rejects_inherited_loss_and_restores_the_owner() {
    use Event::*;
    let fake = Fake::default();
    fake.inherited_owner.set(Some((6, 1)));
    assert!(temporarily_cloak(&fake, &[hwnd(1), hwnd(2)], &[hwnd(6), hwnd(7)], || fake.read()).is_err());
    assert_eq!(*fake.events.borrow(), [Set(1, true), Set(2, true), Flush, Set(2, false), Set(1, false), Flush]);
    assert!(!fake.cloaked(hwnd(6)).unwrap());
    fake.assert_original();
}

#[test]
fn window_cloak_restores_after_read_error() {
    let fake = Fake::default();
    let result = temporarily_cloak(&fake, &[hwnd(1), hwnd(2)], &[], || {
        fake.read()?;
        Err::<(), _>(io::Error::other("read failed"))
    });
    assert_eq!(result.unwrap_err().to_string(), "read failed");
    fake.assert_original();
}

#[test]
fn window_cloak_checks_ownership_before_any_change() {
    let fake = Fake::default();
    let result = temporarily_cloak(&fake, &[hwnd(1), hwnd(5)], &[], || fake.read());
    assert!(result.is_err());
    assert!(fake.events.borrow().is_empty());
    fake.assert_original();
}

#[test]
fn window_cloak_does_not_read_after_partial_hide_or_failed_verification() {
    for case in 0..3 {
        let fake = Fake::default();
        match case {
            0 => fake.fail_hide.set(Some(2)),
            1 => fake.ignore_hide.set(Some(2)),
            _ => fake.fail_flush_once.set(true),
        }
        assert!(temporarily_cloak(&fake, &[hwnd(1), hwnd(2)], &[], || fake.read()).is_err());
        assert!(!fake.events.borrow().contains(&Event::Read));
        fake.assert_original();
    }
}

#[test]
fn window_cloak_rejects_frame_if_dwm_acknowledges_but_does_not_uncloak() {
    use Event::*;
    let fake = Fake::default();
    fake.ignore_restore_once.set(Some(2));
    let result = temporarily_cloak(&fake, &[hwnd(1), hwnd(2)], &[], || fake.read());
    assert_eq!(result.unwrap_err().to_string(), "Highlight не снял временное скрытие окна");
    assert_eq!(*fake.events.borrow(), [Set(1, true), Set(2, true), Flush, Read, Set(2, false), Set(1, false), Flush, Set(2, false), Flush]);
    fake.assert_original();
}

#[test]
fn window_cloak_does_not_retry_uncloaking_a_shell_hidden_window() {
    use Event::*;
    let fake = Fake::default();
    let result = temporarily_cloak(&fake, &[hwnd(1), hwnd(2)], &[], || {
        let frame = fake.read()?;
        fake.shell_cloaked.set(Some(2));
        Ok(frame)
    });
    assert_eq!(result.unwrap(), 0x123456);
    assert_eq!(*fake.events.borrow(), [Set(1, true), Set(2, true), Flush, Read, Set(2, false), Set(1, false), Flush]);
    assert!(fake.cloaked(hwnd(2)).unwrap());
    fake.assert_original();
}

#[test]
fn window_cloak_retries_unverified_restores_after_flush_error() {
    use Event::*;
    let fake = Fake::default();
    let result = temporarily_cloak(&fake, &[hwnd(1), hwnd(2)], &[], || {
        let frame = fake.read()?;
        fake.fail_flush_once.set(true);
        Ok(frame)
    });
    assert_eq!(result.unwrap_err().to_string(), "flush failed");
    assert_eq!(*fake.events.borrow(), [Set(1, true), Set(2, true), Flush, Read, Set(2, false), Set(1, false), Flush, Set(2, false), Set(1, false), Flush]);
    fake.assert_original();
}

#[test]
fn window_cloak_rejects_frame_if_restore_fails_and_retries_failed_window() {
    use Event::*;
    let fake = Fake::default();
    fake.fail_restore_once.set(Some(2));
    let result = temporarily_cloak(&fake, &[hwnd(1), hwnd(2)], &[], || fake.read());
    assert_eq!(result.unwrap_err().to_string(), "restore failed");
    assert_eq!(*fake.events.borrow(), [Set(1, true), Set(2, true), Flush, Read, Set(2, false), Set(1, false), Flush, Set(2, false), Flush]);
    fake.assert_original();
}
