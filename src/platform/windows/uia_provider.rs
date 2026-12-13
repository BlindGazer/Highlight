//! COM boundary for the accessibility metadata of a GPUI window.
use std::{cell::RefCell, ffi::c_void, io, ptr::null_mut, sync::{Arc, Mutex, Weak}};

use windows::{
    Win32::{
        Foundation::{E_NOTIMPL, E_POINTER, HWND, S_OK},
        System::{Com::SAFEARRAY, Threading::GetCurrentThreadId},
        System::Variant::VARIANT,
        UI::Accessibility::{
            IInvokeProvider, IInvokeProvider_Impl, IRawElementProviderSimple, ProviderOptions, ProviderOptions_ServerSideProvider,
            UIA_AutomationFocusChangedEventId, UIA_E_ELEMENTNOTENABLED, UIA_InvokePatternId,
            UiaClientsAreListening, UiaRaiseAutomationEvent,
            ProviderOptions_UseComThreading, UIA_E_ELEMENTNOTAVAILABLE, UIA_PATTERN_ID,
            UIA_PROPERTY_ID, UiaHostProviderFromHwnd, UiaReturnRawElementProvider,
            NavigateDirection, UiaRect, UiaRootObjectId, UIA_IsOffscreenPropertyId,
            UIA_MenuControlTypeId, UIA_MenuItemControlTypeId, UIA_WindowControlTypeId,
        },
    },
    core::{HRESULT, IUnknown, IUnknownImpl, IUnknown_Vtbl, Interface, Result, implement},
};
use windows_core::interface;
use windows::Win32::UI::Accessibility::{IToggleProvider, IToggleProvider_Impl, ToggleState, UIA_TogglePatternId, UIA_ToggleToggleStatePropertyId};

use super::{
    uia_fragment::{FragmentAbi, FragmentAbi_Impl, FragmentRootAbi, FragmentRootAbi_Impl},
    uia_properties::ElementProperties,
    uia_tree::{SettingsButtons, SettingsNode},
};
use windows_sys::Win32::{
    Foundation::{HWND as RawHwnd, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::ClientToScreen,
    UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::GetFocus, Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
         WindowsAndMessaging::{GetClientRect, GetForegroundWindow, GetWindowRect, IsIconic, IsWindowVisible, WM_DESTROY, WM_GETOBJECT, WM_NCDESTROY, WM_SETFOCUS}},
};

#[derive(Clone)]
enum Items {
    Settings(Arc<Mutex<Option<SettingsButtons>>>),
    Tray(super::tray_window::TraySnapshot, isize),
    Buttons(super::ink_windows::ButtonsSnapshot, isize),
    Ink {
        snapshot: super::ink_windows::InkSnapshot,
        generation: usize,
        session: isize,
    },
}

impl Items {
    fn nodes(&self) -> impl Iterator<Item = SettingsNode> {
        use SettingsNode::*;
        let fixed: &[SettingsNode] = match self {
            Self::Settings(_) => &[ChooseFolder, DisableFolder, DeleteDrafts],
            Self::Tray(..) => &SettingsNode::TRAY_CHILDREN,
            Self::Ink { .. } | Self::Buttons(..) => &[],
        };
        fixed.iter().copied().chain(self.dynamic_nodes())
    }

    fn dynamic_nodes(&self) -> Vec<SettingsNode> {
        if let Self::Settings(snapshot) = self {
            return snapshot.lock().ok().and_then(|items| items.as_ref().map(|items|
                (0..3).map(SettingsNode::Capture).filter(|&node| items.properties(node, false).is_some()).collect()
            )).unwrap_or_default();
        }
        if let Self::Buttons(snapshot, _) = self {
            return snapshot.lock().ok().and_then(|items| items.as_ref().map(|items| {
                items.iter().map(|item| SettingsNode::InkItem(item.button as u8)).collect()
            })).unwrap_or_default();
        }
        SettingsNode::ink_children(self.ink_len()).collect()
    }

    fn navigate(&self, node: SettingsNode, direction: NavigateDirection) -> Option<SettingsNode> {
        match self {
            Self::Settings(_) => {
                {
                    let nodes: Vec<_> = self.nodes().collect();
                    if nodes.len() > 3 {
                        let index = if node == SettingsNode::Root { node }
                            else { SettingsNode::InkItem(nodes.iter().position(|&item| item == node)? as u8) };
                        return match index.navigate_ink(nodes.len(), direction)? {
                            SettingsNode::InkItem(index) => nodes.get(usize::from(index)).copied(),
                            parent => Some(parent),
                        };
                    }
                }
                node.navigate(direction)
            },
            Self::Tray(..) => node.navigate_tray(direction),
            Self::Ink { .. } => node.navigate_ink(self.ink_len(), direction),
            Self::Buttons(..) => {
                let nodes = self.dynamic_nodes();
                let index = if node == SettingsNode::Root { node }
                    else { SettingsNode::InkItem(nodes.iter().position(|&item| item == node)? as u8) };
                match index.navigate_ink(nodes.len(), direction)? {
                    SettingsNode::InkItem(index) => nodes.get(usize::from(index)).copied(),
                    parent => Some(parent),
                }
            }
        }
    }

    fn ink_len(&self) -> usize {
        if let Self::Buttons(snapshot, _) = self {
            return snapshot.lock().ok().and_then(|items| items.as_ref().map(|a| a.len())).unwrap_or(0);
        }
        let Self::Ink { snapshot, .. } = self else { return 0; };
        snapshot.lock().ok().and_then(|items| items.as_ref().map(Vec::len)).unwrap_or(0)
    }

    fn with_ink_item<R>(&self, node: SettingsNode, f: impl FnOnce(&crate::ui::ink_menu::InkAutomationItem) -> R) -> Option<R> {
        let (Self::Ink { snapshot, .. }, SettingsNode::InkItem(index)) = (self, node) else { return None; };
        let items = snapshot.lock().ok()?;
        items.as_ref()?.get(usize::from(index)).map(f)
    }

    fn button(&self, node: SettingsNode) -> Option<crate::ui::toolbar::ToolbarItem> {
        let (Self::Buttons(snapshot, _), SettingsNode::InkItem(index)) = (self, node) else { return None; };
        snapshot.lock().ok()?.as_ref()?.iter().find(|item| item.button as u8 == index).cloned()
    }

    fn properties(&self, node: SettingsNode, focused: bool) -> Option<ElementProperties<'static>> {
        match self {
            Self::Settings(items) => items.lock().ok()?.as_ref()?.properties(node, focused),
            Self::Tray(items, _) => {
                let items = items.lock().ok()?;
                let item = items.as_ref()?.iter().find(|item| tray_node(item.item.action) == Some(node))?;
                Some(ElementProperties { name: item.item.name, automation_id: Some(if node == SettingsNode::TraySettings { "tray-settings" } else { "tray-exit" }), role: windows::Win32::UI::Accessibility::UIA_MenuItemControlTypeId, enabled: true, keyboard_focusable: true, has_keyboard_focus: focused && item.focused, selected: None })
            }
            Self::Buttons(..) => self.button(node).map(|item| ElementProperties {
                name: item.name, automation_id: None, role: windows::Win32::UI::Accessibility::UIA_ButtonControlTypeId,
                enabled: true, keyboard_focusable: true, has_keyboard_focus: focused && item.focused,
                selected: matches!(item.button, crate::ui::toolbar::Button::Pen | crate::ui::toolbar::Button::Marker | crate::ui::toolbar::Button::Rectangle | crate::ui::toolbar::Button::Ellipse).then_some(item.selected),
            }),
            Self::Ink { .. } => self.with_ink_item(node, |item| ElementProperties {
                name: item.name, automation_id: None,
                role: windows::Win32::UI::Accessibility::UIA_MenuItemControlTypeId,
                enabled: true, keyboard_focusable: true,
                has_keyboard_focus: focused && item.focused, selected: item.selected,
            }),
        }
    }
    fn bounds(&self, node: SettingsNode) -> Option<crate::ui::automation_geometry::AutomationRect> {
        match self {
            Self::Settings(items) => items.lock().ok()?.as_ref()?.bounds(node),
            Self::Tray(items, _) => {
                let items = items.lock().ok()?;
                *items.as_ref()?.iter().find(|item| tray_node(item.item.action) == Some(node))?.bounds.lock().ok()?
            }
            Self::Buttons(..) => *self.button(node)?.bounds.lock().ok()?,
            Self::Ink { .. } => self.with_ink_item(node, |item| item.bounds.lock().ok().and_then(|bounds| *bounds)).flatten(),
        }
    }
}

fn tray_node(action: crate::ui::tray_menu::Action) -> Option<SettingsNode> {
    use crate::ui::tray_menu::Action;
    match action { Action::Settings => Some(SettingsNode::TraySettings), Action::Exit => Some(SettingsNode::TrayExit), Action::Dismiss => None }
}

struct SettingsRoot {
    hwnd: RawHwnd,
    _lifetime: Arc<()>,
    provider: IRawElementProviderSimple,
}

thread_local! {
    static BUTTONS_ROOT: RefCell<Option<SettingsRoot>> = const { RefCell::new(None) };
    static TRAY_ROOT: RefCell<Option<SettingsRoot>> = const { RefCell::new(None) };
    static SETTINGS_ROOT: RefCell<Option<SettingsRoot>> = const { RefCell::new(None) };
    static INK_ROOT: RefCell<Option<SettingsRoot>> = const { RefCell::new(None) };
}

const INK_SUBCLASS: usize = 3;
const BUTTONS_SUBCLASS: usize = 4;

pub(super) fn attach_buttons(hwnd: RawHwnd, name: &'static str, snapshot: super::ink_windows::ButtonsSnapshot, session: isize) -> gpui::Result<()> {
    use windows_sys::Win32::UI::Shell::GetWindowSubclass;
    if let Some(attached) = BUTTONS_ROOT.with_borrow(|slot| slot.as_ref().map(|root| root.hwnd)) {
        let mut data = 0;
        // SAFETY: Read our own subclass registration on the GUI thread.
        if attached == hwnd && unsafe { GetWindowSubclass(hwnd, Some(settings_subclass), BUTTONS_SUBCLASS, &mut data) } != 0 && data == session as usize { return Ok(()); }
        return Err(io::Error::other("Different buttons UIA root already attached").into());
    }
    let lifetime = Arc::new(());
    let provider = window_provider_with_buttons(HWND(hwnd), &lifetime, ElementProperties {
        name, automation_id: Some("highlight-ink-buttons"), role: windows::Win32::UI::Accessibility::UIA_ToolBarControlTypeId,
        enabled: true, keyboard_focusable: false, has_keyboard_focus: false, selected: None,
    }, Some(Items::Buttons(snapshot, session)))?;
    // SAFETY: The caller owns this GPUI HWND on this thread.
    if unsafe { SetWindowSubclass(hwnd, Some(settings_subclass), BUTTONS_SUBCLASS, session as usize) } == 0 {
        return Err(io::Error::other("Could not install buttons UIA subclass").into());
    }
    BUTTONS_ROOT.with_borrow_mut(|slot| *slot = Some(SettingsRoot { hwnd, _lifetime: lifetime, provider }));
    Ok(())
}

pub(super) fn detach_buttons(hwnd: RawHwnd) {
    if !BUTTONS_ROOT.with_borrow(|slot| slot.as_ref().is_some_and(|root| root.hwnd == hwnd)) { return; }
    // SAFETY: Remove our registration before any reentrant UIA cleanup.
    unsafe { RemoveWindowSubclass(hwnd, Some(settings_subclass), BUTTONS_SUBCLASS) };
    release_root(hwnd, &BUTTONS_ROOT);
}

pub(super) fn raise_buttons_focus() { raise_focus(&BUTTONS_ROOT); }

pub(super) fn attach_ink(
    hwnd: RawHwnd,
    name: &'static str,
    snapshot: super::ink_windows::InkSnapshot,
    generation: usize,
    session: isize,
) -> gpui::Result<()> {
    if INK_ROOT.with_borrow(Option::is_some) {
        return Err(io::Error::other("Ink UIA root already attached").into());
    }
    let lifetime = Arc::new(());
    let provider = window_provider_with_buttons(HWND(hwnd), &lifetime, ElementProperties {
        name,
        automation_id: Some("highlight-ink-menu"),
        role: UIA_MenuControlTypeId,
        enabled: true,
        keyboard_focusable: false,
        has_keyboard_focus: false,
        selected: None,
    }, Some(Items::Ink { snapshot, generation, session }))?;
    // SAFETY: The caller owns the live popup HWND on this GUI thread.
    if unsafe { SetWindowSubclass(hwnd, Some(settings_subclass), INK_SUBCLASS, 0) } == 0 {
        return Err(io::Error::other("Could not install ink UIA subclass").into());
    }
    INK_ROOT.with_borrow_mut(|slot| *slot = Some(SettingsRoot { hwnd, _lifetime: lifetime, provider }));
    Ok(())
}

pub(super) fn detach_ink(hwnd: RawHwnd) {
    if !INK_ROOT.with_borrow(|slot| slot.as_ref().is_some_and(|root| root.hwnd == hwnd)) {
        return;
    }
    // SAFETY: Only remove our subclass from our GUI-thread HWND. UIA registration
    // cleanup below can reenter the window, so remove the subclass first.
    unsafe { RemoveWindowSubclass(hwnd, Some(settings_subclass), INK_SUBCLASS) };
    release_root(hwnd, &INK_ROOT);
}

pub(super) fn detach_settings(hwnd: RawHwnd) {
    if !SETTINGS_ROOT.with_borrow(|slot| slot.as_ref().is_some_and(|root| root.hwnd == hwnd)) { return; }
    // SAFETY: Revoke this GUI-thread provider before delayed native destruction.
    unsafe { RemoveWindowSubclass(hwnd, Some(settings_subclass), 1) };
    release_root(hwnd, &SETTINGS_ROOT);
}

pub(super) fn attach_settings(
    hwnd: RawHwnd,
    name: &'static str,
    buttons: Arc<Mutex<Option<SettingsButtons>>>,
) -> gpui::Result<()> {
    let attached = SETTINGS_ROOT.with_borrow(|root| root.as_ref().map(|root| root.hwnd));
    if attached == Some(hwnd) { return Ok(()); }
    if attached.is_some() { return Err(io::Error::other("Settings UIA root already attached").into()); }
    let lifetime = Arc::new(());
    let provider = window_provider_with_buttons(HWND(hwnd), &lifetime, ElementProperties {
        name,
        automation_id: Some("highlight-settings"),
        role: UIA_WindowControlTypeId,
        enabled: true,
        keyboard_focusable: false,
        has_keyboard_focus: false,
        selected: None,
    }, Some(Items::Settings(buttons)))?;
    // SAFETY: The caller owns the live Settings HWND on this GUI thread.
    if unsafe { SetWindowSubclass(hwnd, Some(settings_subclass), 1, 0) } == 0 {
        return Err(io::Error::other("Could not install the Settings UIA subclass").into());
    }
    SETTINGS_ROOT.with_borrow_mut(|root| *root = Some(SettingsRoot { hwnd, _lifetime: lifetime, provider }));
    Ok(())
}

pub(super) fn attach_tray(hwnd: RawHwnd, name: &'static str, items: super::tray_window::TraySnapshot, generation: isize) -> gpui::Result<()> {
    if TRAY_ROOT.with_borrow(Option::is_some) { return Err(io::Error::other("Tray UIA root already attached").into()); }
    let lifetime = Arc::new(());
    let provider = window_provider_with_buttons(HWND(hwnd), &lifetime, ElementProperties {
        name, automation_id: Some("highlight-tray"), role: windows::Win32::UI::Accessibility::UIA_MenuControlTypeId,
        enabled: true, keyboard_focusable: false, has_keyboard_focus: false, selected: None,
    }, Some(Items::Tray(items, generation)))?;
    // SAFETY: The caller owns the live popup HWND on this thread.
    if unsafe { SetWindowSubclass(hwnd, Some(settings_subclass), 2, 0) } == 0 {
        return Err(io::Error::other("Could not install tray UIA subclass").into());
    }
    TRAY_ROOT.with_borrow_mut(|slot| *slot = Some(SettingsRoot { hwnd, _lifetime: lifetime, provider }));
    Ok(())
}

pub(super) fn detach_tray(hwnd: RawHwnd) {
    if !TRAY_ROOT.with_borrow(|slot| slot.as_ref().is_some_and(|root| root.hwnd == hwnd)) { return; }
    // SAFETY: The registered tray owns this HWND on this thread. Remove the
    // subclass before UIA unregister, which can dispatch callbacks.
    unsafe { RemoveWindowSubclass(hwnd, Some(settings_subclass), 2) };
    release_root(hwnd, &TRAY_ROOT);
}

pub(super) fn raise_settings_focus() { raise_focus(&SETTINGS_ROOT); }
pub(super) fn raise_tray_focus() { raise_focus(&TRAY_ROOT); }
pub(super) fn raise_ink_focus() { raise_focus(&INK_ROOT); }

fn raise_focus(root_slot: &'static std::thread::LocalKey<RefCell<Option<SettingsRoot>>>) {
    let root = root_slot.with_borrow(|slot| {
        slot.as_ref().map(|root| (root.hwnd, root.provider.clone()))
    });
    let Some((hwnd, provider)) = root else { return; };
    if !has_native_focus(hwnd as usize) { return; }
    // SAFETY: Call UIA on the owner thread without a GPUI or TLS borrow.
    if !unsafe { UiaClientsAreListening() }.as_bool() { return; }
    let Ok(root) = provider.cast::<FragmentRootAbi>() else { return; };
    let mut child = null_mut();
    // SAFETY: The root is live and transfers an owned FragmentAbi pointer on success.
    if unsafe { (root.vtable().GetFocus)(root.as_raw(), &mut child) }.is_err() || child.is_null() { return; }
    let child = unsafe { FragmentAbi::from_raw(child) };
    if let Ok(simple) = child.cast::<IRawElementProviderSimple>() {
        let _ = unsafe { UiaRaiseAutomationEvent(&simple, UIA_AutomationFocusChangedEventId) };
    }
}

fn release_root(hwnd: RawHwnd, slot: &'static std::thread::LocalKey<RefCell<Option<SettingsRoot>>>) {
        // Move out before releasing COM references; no TLS borrow spans Win32 calls.
        let root = slot.with_borrow_mut(|root| {
            if root.as_ref().is_some_and(|root| root.hwnd == hwnd) { root.take() } else { None }
        });
        if let Some(SettingsRoot { _lifetime, provider, .. }) = root {
            drop(_lifetime);
            // SAFETY: This HWND is still on its owner thread. A null provider
            // and zero message parameters clear UIA's provider registrations.
            unsafe {
                UiaReturnRawElementProvider(HWND(hwnd), windows::Win32::Foundation::WPARAM(0),
                    windows::Win32::Foundation::LPARAM(0), None::<&IRawElementProviderSimple>);
            }
            drop(provider);
        }
}

unsafe extern "system" fn settings_subclass(hwnd: RawHwnd, message: u32, wparam: WPARAM, lparam: LPARAM, id: usize, _: usize) -> LRESULT {
    let slot = match id {
        BUTTONS_SUBCLASS => &BUTTONS_ROOT,
        INK_SUBCLASS => &INK_ROOT,
        2 => &TRAY_ROOT,
        _ => &SETTINGS_ROOT,
    };
    if matches!(message, WM_DESTROY | WM_NCDESTROY) {
        if id == 2 { super::tray_window::automation_hwnd_destroyed(hwnd); }
        if id == BUTTONS_SUBCLASS { super::ink_windows::buttons_destroyed(hwnd); }
        if matches!(id, INK_SUBCLASS | BUTTONS_SUBCLASS) {
            // The separate popup_lifecycle subclass owns popup bookkeeping.
            // SAFETY: Remove this subclass before unregistering it with UIA, which can reenter.
            unsafe { RemoveWindowSubclass(hwnd, Some(settings_subclass), id) };
        }
        release_root(hwnd, slot);
        if message == WM_NCDESTROY && !matches!(id, INK_SUBCLASS | BUTTONS_SUBCLASS) {
            // SAFETY: This callback is installed on hwnd and is running on its owner thread.
            unsafe { RemoveWindowSubclass(hwnd, Some(settings_subclass), id) };
        }
    } else if message == WM_SETFOCUS {
        match id {
            BUTTONS_SUBCLASS => super::ink_windows::queue_native_buttons_focus(hwnd),
            INK_SUBCLASS => super::ink_windows::queue_native_automation_focus(hwnd),
            2 => super::tray_window::queue_native_automation_focus(hwnd),
            _ => super::settings_window::queue_automation_focus(),
        }
    } else if message == WM_GETOBJECT && lparam as i32 == UiaRootObjectId {
        let provider = slot.with_borrow(|root| root.as_ref().filter(|root| root.hwnd == hwnd).map(|root| root.provider.clone()));
        if let Some(provider) = provider {
            // SAFETY: Forward the original message parameters with a live COM reference.
            return unsafe { UiaReturnRawElementProvider(HWND(hwnd), windows::Win32::Foundation::WPARAM(wparam), windows::Win32::Foundation::LPARAM(lparam), &provider) }.0;
        }
    }
    // SAFETY: Preserve the remaining subclass chain and normal GPUI handling.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

// Exact IRawElementProviderSimple ABI. The generated windows-rs high-level
// implementation trait cannot express a successful null pattern provider.
#[interface("d6dd68d1-86fd-4332-8666-9abedea2d24c")]
unsafe trait ProviderAbi: IUnknown {
    fn ProviderOptions(&self, value: *mut ProviderOptions) -> HRESULT;
    fn GetPatternProvider(&self, id: UIA_PATTERN_ID, value: *mut *mut c_void) -> HRESULT;
    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID, value: *mut VARIANT) -> HRESULT;
    fn HostRawElementProvider(&self, value: *mut *mut c_void) -> HRESULT;
}

/// The GUI thread must invalidate its sole strong lifetime token before
/// destroying the HWND. UIA calls are routed to the creating COM apartment.
#[implement(ProviderAbi, FragmentAbi, FragmentRootAbi, Agile = false)]
struct WindowProvider {
    hwnd: usize,
    thread_id: u32,
    lifetime: Weak<()>,
    properties: ElementProperties<'static>,
    buttons: Option<Items>,
}

impl WindowProvider {
    fn live(&self) -> Result<()> {
        // SAFETY: Reading the current thread ID has no preconditions.
        if unsafe { GetCurrentThreadId() } != self.thread_id || self.lifetime.strong_count() == 0 {
            Err(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into())
        } else {
            Ok(())
        }
    }

    fn bounds(&self) -> Result<UiaRect> {
        self.live()?;
        let hwnd = self.hwnd as RawHwnd;
        let mut rect = RECT::default();
        // SAFETY: The HWND passed the owner-thread and lifetime checks.
        unsafe {
            if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
                return Ok(empty_bounds());
            }
            if GetWindowRect(hwnd, &mut rect) == 0 {
                return Err(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into());
            }
        }
        Ok(UiaRect {
            left: f64::from(rect.left),
            top: f64::from(rect.top),
            width: (f64::from(rect.right) - f64::from(rect.left)).max(0.),
            height: (f64::from(rect.bottom) - f64::from(rect.top)).max(0.),
        })
    }
}

pub(super) fn has_native_focus(hwnd: usize) -> bool {
    let hwnd = hwnd as RawHwnd;
    // SAFETY: These are read-only queries on the owning GUI thread.
    !hwnd.is_null() && unsafe { GetForegroundWindow() == hwnd && GetFocus() == hwnd }
}

fn empty_bounds() -> UiaRect {
    UiaRect { left: 0., top: 0., width: 0., height: 0. }
}

fn child_bounds(hwnd: usize, buttons: &Items, node: SettingsNode) -> Result<UiaRect> {
    let hwnd = hwnd as RawHwnd;
    // SAFETY: Callers have checked the lifetime and owner thread.
    if unsafe { IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 } {
        return Ok(empty_bounds());
    }
    let edges = buttons.bounds(node);
    let Some(painted) = edges else { return Ok(empty_bounds()); };
    let mut client = RECT::default();
    // SAFETY: The live HWND owns the client area and client is writable.
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 || unsafe { GetClientRect(hwnd, &mut client) } == 0 {
        return Err(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into());
    }
    let width = f64::from(client.right);
    let height = f64::from(client.bottom);
    // Compare native client dimensions at paint and query time; GPUI can
    // report the outer window dimensions during a maximized DPI transition.
    if painted.dpi.round() != f64::from(dpi) || painted.client_size != [width, height] {
        return Ok(empty_bounds());
    }
    let [left, top, right, bottom] = painted.edges;
    let (left, top, right, bottom) = (left.max(0.), top.max(0.), right.min(width), bottom.min(height));
    if left >= right || top >= bottom { return Ok(empty_bounds()); }
    let mut origin = POINT { x: 0, y: 0 };
    // SAFETY: The live HWND owns the client area, and origin is writable.
    if unsafe { ClientToScreen(hwnd, &mut origin) } == 0 {
        return Err(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into());
    }
    Ok(UiaRect {
        left: left + f64::from(origin.x),
        top: top + f64::from(origin.y),
        width: right - left,
        height: bottom - top,
    })
}

fn contains_point(rect: UiaRect, x: f64, y: f64) -> bool {
    x >= rect.left && y >= rect.top && x < rect.left + rect.width && y < rect.top + rect.height
}

fn contains_child_point(rect: UiaRect, x: f64, y: f64) -> bool {
    // Match GPUI Bounds::contains, but never hit a fully clipped child.
    rect.width > 0. && rect.height > 0.
        && x >= rect.left && y >= rect.top
        && x <= rect.left + rect.width && y <= rect.top + rect.height
}

#[cfg(test)]
#[test]
fn point_lookup_uses_half_open_screen_bounds() {
    let rect = || UiaRect { left: -100., top: -50., width: 80., height: 40. };
    assert!(contains_point(rect(), -100., -50.));
    assert!(contains_point(rect(), -20.5, -10.5));
    assert!(!contains_point(rect(), -20., -50.));
    assert!(!contains_point(rect(), -100., -10.));
    assert!(!contains_point(rect(), f64::NAN, -25.));
    assert!(!contains_point(empty_bounds(), 0., 0.));
    assert!(contains_child_point(rect(), -20., -10.));
    assert!(!contains_child_point(rect(), -19.5, -10.));
    assert!(!contains_child_point(empty_bounds(), 0., 0.));
}

impl ProviderAbi_Impl for WindowProvider_Impl {
    unsafe fn ProviderOptions(&self, value: *mut ProviderOptions) -> HRESULT {
        if value.is_null() { return E_POINTER; }
        // SAFETY: COM gives each method writable storage for its out parameter.
        unsafe { value.write(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading) };
        S_OK
    }

    unsafe fn GetPatternProvider(&self, _: UIA_PATTERN_ID, value: *mut *mut c_void) -> HRESULT {
        if value.is_null() { return E_POINTER; }
        // SAFETY: The caller supplies writable interface-pointer storage.
        unsafe { value.write(null_mut()) };
        self.live().map_or_else(|error| error.code(), |()| S_OK)
    }

    unsafe fn GetPropertyValue(&self, id: UIA_PROPERTY_ID, value: *mut VARIANT) -> HRESULT {
        if value.is_null() { return E_POINTER; }
        // SAFETY: This is an out parameter, not an owned input VARIANT.
        unsafe { value.write(VARIANT::default()) };
        match self.live().and_then(|()| self.properties.value(id)) {
            Ok(property) => {
                // SAFETY: Transfer ownership of the result exactly once to UIA.
                unsafe { value.write(property) };
                S_OK
            }
            Err(error) => error.code(),
        }
    }

    unsafe fn HostRawElementProvider(&self, value: *mut *mut c_void) -> HRESULT {
        if value.is_null() { return E_POINTER; }
        // SAFETY: The caller supplies writable interface-pointer storage.
        unsafe { value.write(null_mut()) };
        if let Err(error) = self.live() { return error.code(); }
        // SAFETY: The GUI adapter invalidates this token on the owning thread before HWND destruction.
        match unsafe { UiaHostProviderFromHwnd(HWND(self.hwnd as *mut _)) } {
            Ok(provider) => {
                // SAFETY: Transfer the COM reference to the caller.
                unsafe { value.write(provider.into_raw()) };
                S_OK
            }
            Err(error) => error.code(),
        }
    }
}

impl WindowProvider_Impl {
    fn child_fragment(&self, node: SettingsNode, buttons: &Items) -> FragmentAbi {
        SettingsChild {
            root: self.to_interface::<FragmentRootAbi>(),
            hwnd: self.hwnd,
            lifetime: self.lifetime.clone(),
            thread_id: self.thread_id,
            node,
            buttons: buttons.clone(),
        }.into()
    }
}

// Not published until geometry, focus, and root/child navigation are wired.
impl FragmentAbi_Impl for WindowProvider_Impl {
    unsafe fn Navigate(&self, direction: NavigateDirection, value: *mut *mut c_void) -> HRESULT {
        if value.is_null() { return E_POINTER; }
        // SAFETY: The caller supplies writable interface-pointer storage.
        unsafe { value.write(null_mut()) };
        if let Err(error) = self.live() { return error.code(); }
        match self.buttons.as_ref().map_or_else(|| SettingsNode::Root.navigate(direction), |items| items.navigate(SettingsNode::Root, direction)) {
            None => S_OK,
            Some(node) => {
                let Some(buttons) = &self.buttons else { return E_NOTIMPL };
                let child = self.child_fragment(node, buttons);
                // SAFETY: Transfer the newly owned child reference.
                unsafe { value.write(child.into_raw()) };
                S_OK
            },
        }
    }

    unsafe fn GetRuntimeId(&self, value: *mut *mut SAFEARRAY) -> HRESULT {
        if value.is_null() { return E_POINTER; }
        // SAFETY: The caller supplies writable out storage for one pointer.
        unsafe { value.write(null_mut()) };
        match self.live().and_then(|()| SettingsNode::Root.runtime_id()) {
            Ok(id) => {
                // SAFETY: Transfer the array to the caller, or leave the HWND root null.
                unsafe { value.write(id) };
                S_OK
            }
            Err(error) => error.code(),
        }
    }

    unsafe fn BoundingRectangle(&self, value: *mut UiaRect) -> HRESULT {
        if value.is_null() { return E_POINTER; }
        // SAFETY: The caller supplies writable storage for one UiaRect.
        match self.bounds() {
            Ok(bounds) => {
                unsafe { value.write(bounds) };
                S_OK
            }
            Err(error) => {
                unsafe { value.write(empty_bounds()) };
                error.code()
            }
        }
    }

    unsafe fn GetEmbeddedFragmentRoots(&self, value: *mut *mut SAFEARRAY) -> HRESULT {
        if value.is_null() { return E_POINTER; }
        // SAFETY: The caller supplies writable out storage; Settings embeds no fragments.
        unsafe { value.write(null_mut()) };
        self.live().map_or_else(|error| error.code(), |()| S_OK)
    }

    unsafe fn SetFocus(&self) -> HRESULT {
        E_NOTIMPL
    }

    unsafe fn FragmentRoot(&self, value: *mut *mut c_void) -> HRESULT {
        if value.is_null() { return E_POINTER; }
        // SAFETY: The caller supplies writable interface-pointer storage.
        unsafe { value.write(null_mut()) };
        if let Err(error) = self.live() { return error.code(); }
        let root = self.to_interface::<FragmentRootAbi>();
        // SAFETY: Transfer a new COM reference to the same object.
        unsafe { value.write(root.into_raw()) };
        S_OK
    }
}

impl FragmentRootAbi_Impl for WindowProvider_Impl {
    unsafe fn ElementProviderFromPoint(&self, x: f64, y: f64, value: *mut *mut c_void) -> HRESULT {
        if value.is_null() { return E_POINTER; }
        // SAFETY: The caller supplies writable interface-pointer storage.
        unsafe { value.write(null_mut()) };
        match self.bounds() {
            Ok(rect) if contains_point(rect, x, y) => {
                if let Some(buttons) = &self.buttons {
                    for node in buttons.nodes() {
                        match child_bounds(self.hwnd, buttons, node) {
                            Ok(child) if contains_child_point(child, x, y) => {
                                // SAFETY: Transfer one owned interface reference to the caller.
                                unsafe { value.write(self.child_fragment(node, buttons).into_raw()) };
                                return S_OK;
                            }
                            Ok(_) => {},
                            Err(error) => return error.code(),
                        }
                    }
                }
                let fragment = self.to_interface::<FragmentAbi>();
                // SAFETY: Transfer one owned interface reference to the caller.
                unsafe { value.write(fragment.into_raw()) };
                S_OK
            }
            Ok(_) => S_OK,
            Err(error) => error.code(),
        }
    }

    unsafe fn GetFocus(&self, value: *mut *mut c_void) -> HRESULT {
        if value.is_null() { return E_POINTER; }
        // SAFETY: The caller supplies writable interface-pointer storage.
        unsafe { value.write(null_mut()) };
        if let Err(error) = self.live() { return error.code(); }
        if !has_native_focus(self.hwnd) { return S_OK; }
        let Some(buttons) = &self.buttons else { return S_OK };
        let focused = buttons.nodes().find(|&node| buttons.properties(node, true).is_some_and(|p| p.has_keyboard_focus));
        if let Some(node) = focused {
            // SAFETY: Transfer one reference, after releasing the snapshot lock.
            unsafe { value.write(self.child_fragment(node, buttons).into_raw()) };
        }
        S_OK
    }
}

#[implement(ProviderAbi, FragmentAbi, IInvokeProvider, IToggleProvider, Agile = false)]
struct SettingsChild {
    root: FragmentRootAbi,
    hwnd: usize,
    lifetime: Weak<()>,
    thread_id: u32,
    node: SettingsNode,
    buttons: Items,
}

impl SettingsChild {
    fn check_live(&self) -> Result<()> {
        if unsafe { GetCurrentThreadId() } != self.thread_id || self.lifetime.strong_count() == 0 {
            return Err(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into());
        }
        Ok(())
    }
}

impl SettingsChild {
    fn command(&self) -> Option<crate::ui::settings::FolderCommand> {
        use crate::ui::settings::FolderCommand;
        match self.node {
            SettingsNode::ChooseFolder => Some(FolderCommand::Choose),
            SettingsNode::DisableFolder => Some(FolderCommand::Disable),
            SettingsNode::DeleteDrafts => self.buttons.properties(self.node, false).filter(|p| p.enabled).map(|_| FolderCommand::RequestClear),
            SettingsNode::Capture(_) => None,
            SettingsNode::Root | SettingsNode::TraySettings | SettingsNode::TrayExit | SettingsNode::InkItem(_) => None,
        }
    }

    fn enabled_command(&self) -> Result<crate::ui::settings::FolderCommand> {
        self.check_live()?;
        let command = self.command().ok_or_else(|| windows::core::Error::from(E_NOTIMPL))?;
        let enabled = self.buttons.properties(self.node, false).map(|p| p.enabled).ok_or_else(|| windows::core::Error::from(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32)))?;
        if !enabled {
            return Err(HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into());
        }
        Ok(command)
    }
}

impl IInvokeProvider_Impl for SettingsChild_Impl {
    fn Invoke(&self) -> Result<()> {
        if self.node == SettingsNode::Capture(2) {
            self.check_live()?;
            let available = self.buttons.properties(self.node, false).is_some_and(|p| p.enabled);
            if available && super::settings_window::post_capture_action(self.hwnd as RawHwnd, true) { return Ok(()); }
            return Err(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into());
        }
        if let Items::Buttons(_, session) = &self.buttons {
            self.check_live()?;
            if self.buttons.button(self.node).is_some_and(|item| super::ink_windows::invoke_button(self.hwnd as RawHwnd, *session, item.button)) { return Ok(()); }
            return Err(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into());
        }
        if let Items::Ink { generation, session, .. } = &self.buttons {
            self.check_live()?;
            if self.buttons.with_ink_item(self.node, |item| item.choice).is_some_and(|choice| {
                super::ink_windows::invoke_automation(self.hwnd as RawHwnd, *generation, *session, choice)
            }) { return Ok(()); }
            return Err(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into());
        }
        if let Items::Tray(_, generation) = &self.buttons {
            self.check_live()?;
            use crate::ui::tray_menu::Action;
            let action = match self.node { SettingsNode::TraySettings => Action::Settings, SettingsNode::TrayExit => Action::Exit, _ => return Err(E_NOTIMPL.into()) };
            if self.buttons.properties(self.node, false).is_some() && super::tray_window::invoke_automation(self.hwnd as RawHwnd, *generation, action) { return Ok(()); }
            return Err(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into());
        }
        let command = self.enabled_command()?;
        if super::settings_window::post_automation_invoke(self.hwnd as RawHwnd, command) {
            Ok(())
        } else {
            Err(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into())
        }
    }
}

impl IToggleProvider_Impl for SettingsChild_Impl {
    fn Toggle(&self) -> Result<()> {
        self.check_live()?;
        if self.node != SettingsNode::Capture(0) { return Err(E_NOTIMPL.into()); }
        if !self.buttons.properties(self.node, false).is_some_and(|p| p.enabled) {
            return Err(HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into());
        }
        if super::settings_window::post_capture_action(self.hwnd as RawHwnd, false) { Ok(()) }
        else { Err(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into()) }
    }

    fn ToggleState(&self) -> Result<ToggleState> {
        self.check_live()?;
        if self.node != SettingsNode::Capture(0) { return Err(E_NOTIMPL.into()); }
        let Items::Settings(snapshot) = &self.buttons else { return Err(E_NOTIMPL.into()); };
        snapshot.lock().ok().and_then(|slot| slot.as_ref()?.capture_state()).map(ToggleState)
            .ok_or_else(|| HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into())
    }
}

// All non-null out parameters are writable storage supplied by the COM caller.
impl ProviderAbi_Impl for SettingsChild_Impl {
    unsafe fn ProviderOptions(&self, value: *mut ProviderOptions) -> HRESULT {
        if value.is_null() { return E_POINTER; }
        unsafe { value.write(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading) };
        S_OK
    }

    unsafe fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID, value: *mut *mut c_void) -> HRESULT {
        if value.is_null() { return E_POINTER; }
        unsafe { value.write(null_mut()) };
        if let Err(error) = self.check_live() { return error.code(); }
        if matches!(self.node, SettingsNode::InkItem(_)) && self.buttons.properties(self.node, false).is_none() {
            return HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32);
        }
        if self.buttons.properties(self.node, false).is_some() {
            if pattern == UIA_TogglePatternId && self.node == SettingsNode::Capture(0) {
                unsafe { value.write(self.to_interface::<IToggleProvider>().into_raw()) };
                return S_OK;
            }
            if pattern == UIA_InvokePatternId && self.node == SettingsNode::Capture(2) {
                unsafe { value.write(self.to_interface::<IInvokeProvider>().into_raw()) };
                return S_OK;
            }
        }
        if pattern == UIA_InvokePatternId && (self.command().is_some() || matches!(self.node, SettingsNode::TraySettings | SettingsNode::TrayExit | SettingsNode::InkItem(_))) {
            unsafe { value.write(self.to_interface::<IInvokeProvider>().into_raw()) };
        }
        S_OK
    }

    unsafe fn GetPropertyValue(&self, id: UIA_PROPERTY_ID, value: *mut VARIANT) -> HRESULT {
        if value.is_null() { return E_POINTER; }
        unsafe { value.write(VARIANT::default()) };
        if let Err(error) = self.check_live() { return error.code(); }
        let native_focus = has_native_focus(self.hwnd);
        let properties = self.buttons.properties(self.node, native_focus);
        let Some(properties) = properties else {
            return HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32);
        };
        use windows::Win32::UI::Accessibility::{ExpandCollapseState_Collapsed, ExpandCollapseState_Expanded, UIA_ExpandCollapseExpandCollapseStatePropertyId};
        use crate::ui::toolbar::Button::*;
        if id == UIA_ToggleToggleStatePropertyId && self.node == SettingsNode::Capture(0) {
            return match self.ToggleState() {
                Ok(state) => { unsafe { value.write(super::uia_properties::integer(state.0)) }; S_OK }
                Err(error) => error.code(),
            };
        }
        let property = if id == UIA_ExpandCollapseExpandCollapseStatePropertyId && let Some(item) = self.buttons.button(self.node)
            && matches!(item.button, Rectangle | Ellipse | Shape | Palette | Width | Dim | More) {
            let state = if item.expanded { ExpandCollapseState_Expanded } else { ExpandCollapseState_Collapsed };
            Ok(super::uia_properties::integer(state.0))
        } else if id == UIA_IsOffscreenPropertyId {
            child_bounds(self.hwnd, &self.buttons, self.node)
                .map(|rect| super::uia_properties::flag(rect.width <= 0. || rect.height <= 0.))
        } else {
            properties.value(id)
        };
        match property {
            Ok(property) => { unsafe { value.write(property) }; S_OK }
            Err(error) => error.code(),
        }
    }

    unsafe fn HostRawElementProvider(&self, value: *mut *mut c_void) -> HRESULT {
        if value.is_null() { return E_POINTER; }
        // Virtual children do not have their own HWND host.
        unsafe { value.write(null_mut()) };
        self.check_live().map_or_else(|e| e.code(), |()| S_OK)
    }
}

impl FragmentAbi_Impl for SettingsChild_Impl {
    unsafe fn Navigate(&self, direction: NavigateDirection, value: *mut *mut c_void) -> HRESULT {
        if value.is_null() { return E_POINTER; }
        unsafe { value.write(null_mut()) };
        if let Err(error) = self.check_live() { return error.code(); }
        let Some(node) = self.buttons.navigate(self.node, direction) else { return S_OK };
        let fragment: FragmentAbi = if node == SettingsNode::Root {
            match self.root.cast() {
                Ok(root) => root,
                Err(error) => return error.code(),
            }
        } else {
            SettingsChild {
                root: self.root.clone(), hwnd: self.hwnd, lifetime: self.lifetime.clone(),
                thread_id: self.thread_id, node, buttons: self.buttons.clone(),
            }.into()
        };
        unsafe { value.write(fragment.into_raw()) };
        S_OK
    }

    unsafe fn GetRuntimeId(&self, value: *mut *mut SAFEARRAY) -> HRESULT {
        if value.is_null() { return E_POINTER; }
        unsafe { value.write(null_mut()) };
        match self.check_live().and_then(|()| self.node.runtime_id()) {
            Ok(id) => { unsafe { value.write(id) }; S_OK }
            Err(error) => error.code(),
        }
    }

    unsafe fn BoundingRectangle(&self, value: *mut UiaRect) -> HRESULT {
        if value.is_null() { return E_POINTER; }
        unsafe { value.write(empty_bounds()) };
        match self.check_live().and_then(|()| child_bounds(self.hwnd, &self.buttons, self.node)) {
            Ok(rect) => { unsafe { value.write(rect) }; S_OK }
            Err(error) => error.code(),
        }
    }

    unsafe fn GetEmbeddedFragmentRoots(&self, value: *mut *mut SAFEARRAY) -> HRESULT {
        if value.is_null() { return E_POINTER; }
        unsafe { value.write(null_mut()) };
        self.check_live().map_or_else(|e| e.code(), |()| S_OK)
    }

    unsafe fn SetFocus(&self) -> HRESULT {
        if let Items::Buttons(_, session) = &self.buttons {
            if let Err(error) = self.check_live() { return error.code(); }
            let focused = self.buttons.button(self.node).is_some_and(|item| super::ink_windows::focus_button(self.hwnd as RawHwnd, *session, item.button));
            return if focused { S_OK } else { HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32) };
        }
        if let Items::Ink { generation, session, .. } = &self.buttons {
            if let Err(error) = self.check_live() { return error.code(); }
            let focused = self.buttons.with_ink_item(self.node, |item| item.choice).is_some_and(|choice| {
                super::ink_windows::focus_automation(self.hwnd as RawHwnd, *generation, *session, choice)
            });
            return if focused { S_OK } else { HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32) };
        }
        if let Items::Tray(_, generation) = &self.buttons {
            if let Err(error) = self.check_live() { return error.code(); }
            use crate::ui::tray_menu::Action;
            let action = match self.node { SettingsNode::TraySettings => Action::Settings, SettingsNode::TrayExit => Action::Exit, _ => return E_NOTIMPL };
            return if super::tray_window::focus_automation(self.hwnd as RawHwnd, *generation, action) { S_OK } else { HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32) };
        }
        if let SettingsNode::Capture(index @ (0 | 2)) = self.node {
            if let Err(error) = self.check_live() { return error.code(); }
            let Some(properties) = self.buttons.properties(self.node, false) else {
                return HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32);
            };
            if !properties.enabled { return HRESULT(UIA_E_ELEMENTNOTENABLED as i32); }
            return if super::settings_window::automation_focus_capture(self.hwnd as RawHwnd, index == 2) {
                S_OK
            } else {
                HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32)
            };
        }
        match self.enabled_command() {
            Ok(command) if super::settings_window::automation_focus(self.hwnd as RawHwnd, command) => S_OK,
            Ok(_) => HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32),
            Err(error) => error.code(),
        }
    }

    unsafe fn FragmentRoot(&self, value: *mut *mut c_void) -> HRESULT {
        if value.is_null() { return E_POINTER; }
        unsafe { value.write(null_mut()) };
        if let Err(error) = self.check_live() { return error.code(); }
        unsafe { value.write(self.root.clone().into_raw()) };
        S_OK
    }
}

#[cfg(test)]
fn window_provider(
    hwnd: HWND,
    lifetime: &Arc<()>,
    properties: ElementProperties<'static>,
) -> Result<IRawElementProviderSimple> {
    window_provider_with_buttons(hwnd, lifetime, properties, None)
}

fn window_provider_with_buttons(
    hwnd: HWND,
    lifetime: &Arc<()>,
    properties: ElementProperties<'static>,
    buttons: Option<Items>,
) -> Result<IRawElementProviderSimple> {
    let provider: ProviderAbi = WindowProvider {
        hwnd: hwnd.0 as usize,
        // SAFETY: The constructor is called by the GUI thread.
        thread_id: unsafe { GetCurrentThreadId() },
        lifetime: Arc::downgrade(lifetime),
        properties,
        buttons,
    }.into();
    provider.cast()
}

#[cfg(test)]
#[test]
fn hidden_hwnd_attachment_is_idempotent_and_revokes_retained_provider() {
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
    use windows_sys::Win32::UI::{Shell::GetWindowSubclass, WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP}};

    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) { unsafe { OleUninitialize() }; }
    }
    struct HiddenWindow(RawHwnd);
    impl Drop for HiddenWindow {
        fn drop(&mut self) { unsafe { DestroyWindow(self.0) }; }
    }

    // SAFETY: This test owns its OLE initialization and never shows the HWND.
    unsafe { OleInitialize(None) }.unwrap();
    let _apartment = Apartment;
    let hwnd = unsafe {
        CreateWindowExW(0, windows::core::w!("STATIC").as_ptr(), std::ptr::null(), WS_POPUP,
            0, 0, 16, 16, null_mut(), null_mut(), null_mut(), std::ptr::null())
    };
    assert!(!hwnd.is_null(), "{}", io::Error::last_os_error());
    let window = HiddenWindow(hwnd);
    let buttons = Arc::new(Mutex::new(None));
    attach_settings(hwnd, "Settings", buttons.clone()).unwrap();
    let provider = || SETTINGS_ROOT.with_borrow(|root| root.as_ref().unwrap().provider.clone());
    let retained = provider();
    attach_settings(hwnd, "Settings", buttons).unwrap();
    assert_eq!(retained.as_raw(), provider().as_raw());
    let mut data = 0;
    // SAFETY: The HWND is live on this thread and data is writable.
    assert_ne!(unsafe { GetWindowSubclass(hwnd, Some(settings_subclass), 1, &mut data) }, 0);
    let fragment: FragmentAbi = retained.cast().unwrap();
    let root_bounds = |bounds: &mut UiaRect| unsafe {
        (fragment.vtable().BoundingRectangle)(fragment.as_raw(), bounds)
    };
    let mut bounds = empty_bounds();
    assert_eq!(root_bounds(&mut bounds), S_OK);
    assert_eq!(bounds.width, 0.);
    detach_settings(hwnd);
    assert!(SETTINGS_ROOT.with_borrow(Option::is_none));
    assert_eq!(root_bounds(&mut bounds), HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32));
    // Reattach before the old native window is destroyed. Old references stay invalid.
    attach_settings(hwnd, "Settings", Arc::new(Mutex::new(None))).unwrap();
    assert_ne!(retained.as_raw(), provider().as_raw());
    assert_eq!(root_bounds(&mut bounds), HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32));
    drop(window);
    assert!(SETTINGS_ROOT.with_borrow(Option::is_none));
    assert_eq!(root_bounds(&mut bounds), HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32));
}

#[cfg(test)]
#[test]
fn buttons_attachment_is_scoped_to_session_and_hwnd() {
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP};
    struct Apartment;
    impl Drop for Apartment { fn drop(&mut self) { unsafe { OleUninitialize() }; } }
    struct HiddenWindow(RawHwnd);
    impl Drop for HiddenWindow { fn drop(&mut self) { unsafe { DestroyWindow(self.0) }; } }
    // SAFETY: This thread owns OLE initialization and the never-shown fixture window.
    unsafe { OleInitialize(None) }.unwrap();
    let _apartment = Apartment;
    let hwnd = unsafe { CreateWindowExW(0, windows::core::w!("STATIC").as_ptr(), std::ptr::null(), WS_POPUP,
        0, 0, 16, 16, null_mut(), null_mut(), null_mut(), std::ptr::null()) };
    assert!(!hwnd.is_null());
    let window = HiddenWindow(hwnd);
    let snapshot = Arc::new(Mutex::new(None));
    attach_buttons(hwnd, "Toolbar", snapshot.clone(), 1).unwrap();
    let root = || BUTTONS_ROOT.with_borrow(|slot| slot.as_ref().unwrap().provider.clone());
    let original = root();
    attach_buttons(hwnd, "Toolbar", snapshot.clone(), 1).unwrap();
    assert_eq!(root().as_raw(), original.as_raw());
    assert!(attach_buttons(hwnd, "Toolbar", snapshot.clone(), 2).is_err());
    detach_buttons(hwnd);
    attach_buttons(hwnd, "Toolbar", snapshot, 2).unwrap();
    assert_ne!(root().as_raw(), original.as_raw());
    let simple: ProviderAbi = original.cast().unwrap();
    let mut out = null_mut();
    // SAFETY: Query a retained reference after the underlying attachment changed.
    assert_eq!(unsafe { simple.GetPatternProvider(UIA_InvokePatternId, &mut out) }, HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32));
    drop(window);
    assert!(BUTTONS_ROOT.with_borrow(Option::is_none));
}

#[cfg(test)]
#[test]
fn ink_item_exposes_invoke_and_rejects_a_withdrawn_snapshot() {
    use crate::ui::ink_menu::{Choice, InkAutomationItem};
    let lifetime = Arc::new(());
    let snapshot = Arc::new(Mutex::new(Some(vec![InkAutomationItem {
        choice: Choice::PickRgb, name: "Choose RGB", selected: None,
        focused: false, bounds: Default::default(),
    }])));
    let child: FragmentAbi = SettingsChild {
        root: window_provider(HWND(null_mut()), &lifetime, ElementProperties {
            name: "Menu", automation_id: None, role: UIA_MenuControlTypeId,
            enabled: true, keyboard_focusable: false, has_keyboard_focus: false, selected: None,
        }).unwrap().cast().unwrap(),
        hwnd: 0, lifetime: Arc::downgrade(&lifetime), thread_id: unsafe { GetCurrentThreadId() },
        node: SettingsNode::InkItem(0), buttons: Items::Ink { snapshot: snapshot.clone(), generation: 1, session: 1 },
    }.into();
    let simple: ProviderAbi = child.cast().unwrap();
    let mut pattern = null_mut();
    // SAFETY: Both interfaces are owned on this thread; the out pointer is writable.
    unsafe {
        assert_eq!(simple.GetPatternProvider(UIA_InvokePatternId, &mut pattern), S_OK);
        assert!(!pattern.is_null());
        let retained = IInvokeProvider::from_raw(pattern);
        *snapshot.lock().unwrap() = None;
        let unavailable = HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32);
        assert_eq!(simple.GetPatternProvider(UIA_InvokePatternId, &mut pattern), unavailable);
        assert!(pattern.is_null());
        assert_eq!(retained.Invoke().unwrap_err().code(), unavailable);
        assert_eq!((child.vtable().SetFocus)(child.as_raw()), unavailable);
    }
}

#[cfg(test)]
#[test]
fn buttons_fragment_follows_live_snapshot_and_revokes_held_pattern() {
    use crate::ui::toolbar::{Button::*, ToolbarItem};
    use windows::Win32::UI::Accessibility::{NavigateDirection_FirstChild, NavigateDirection_NextSibling, UIA_ButtonControlTypeId, UIA_ExpandCollapseExpandCollapseStatePropertyId, ExpandCollapseState_Expanded};
    let row = [(Pen, "Pen"), (Marker, "Marker"), (Rectangle, "Rectangle"), (Ellipse, "Ellipse"), (Shape, "Shape"), (Palette, "Color"), (Width, "Width"), (Dim, "Dim"), (Camera, "Camera")];
    let snapshot = Arc::new(Mutex::new(Some(row.into_iter().map(|(button, name)| ToolbarItem {
        button, name, focused: button == Palette, selected: button == Pen, expanded: button == Palette, bounds: Default::default(),
    }).collect())));
    let items = Items::Buttons(snapshot.clone(), 1);
    let mut next = items.navigate(SettingsNode::Root, NavigateDirection_FirstChild);
    assert_eq!(items.nodes().count(), row.len());
    for (button, name) in row {
        let node = next.unwrap();
        assert_eq!(items.button(node).unwrap().button, button);
        assert_eq!(items.properties(node, true).unwrap().name, name);
        next = items.navigate(node, NavigateDirection_NextSibling);
    }
    assert!(next.is_none());
    assert_eq!(items.properties(SettingsNode::InkItem(0), false).unwrap().selected, Some(true));
    let palette = SettingsNode::InkItem(5);
    let props = items.properties(palette, true).unwrap();
    assert_eq!((props.name, props.role, props.has_keyboard_focus, props.selected), ("Color", UIA_ButtonControlTypeId, true, None));
    assert!(!items.properties(palette, false).unwrap().has_keyboard_focus);
    // At this width "More" occupies Dim's old ordinal. The held Dim
    // fragment must not silently become an action on the new command.
    {
        let mut snapshot = snapshot.lock().unwrap();
        let row = snapshot.as_mut().unwrap();
        row.retain(|item| !matches!(item.button, Shape | Dim));
        row.insert(row.len() - 1, ToolbarItem {
            button: More, name: "More", focused: false, selected: false,
            expanded: false, bounds: Default::default(),
        });
    }
    let dim = SettingsNode::InkItem(Dim as u8);
    let more = SettingsNode::InkItem(More as u8);
    assert!(items.button(dim).is_none());
    assert!(items.navigate(dim, NavigateDirection_NextSibling).is_none());
    assert_eq!(items.navigate(SettingsNode::InkItem(Width as u8), NavigateDirection_NextSibling), Some(more));
    assert_eq!(items.button(more).unwrap().name, "More");
    assert_eq!(items.properties(palette, true).unwrap().name, "Color");
    let lifetime = Arc::new(());
    let child: FragmentAbi = SettingsChild {
        root: window_provider(HWND(null_mut()), &lifetime, ElementProperties {
            name: "Ink", automation_id: None, role: UIA_WindowControlTypeId, enabled: true,
            keyboard_focusable: false, has_keyboard_focus: false, selected: None,
        }).unwrap().cast().unwrap(),
        hwnd: 0, lifetime: Arc::downgrade(&lifetime), thread_id: unsafe { GetCurrentThreadId() }, node: palette, buttons: items,
    }.into();
    let simple: ProviderAbi = child.cast().unwrap();
    let mut pattern = null_mut();
    // SAFETY: Query owned interfaces on their creating thread, using writable out storage.
    unsafe {
        let mut value = VARIANT::default();
        assert_eq!(simple.GetPropertyValue(UIA_ExpandCollapseExpandCollapseStatePropertyId, &mut value), S_OK);
        assert_eq!(value.Anonymous.Anonymous.vt, windows::Win32::System::Variant::VT_I4);
        assert_eq!(value.Anonymous.Anonymous.Anonymous.lVal, ExpandCollapseState_Expanded.0);
        assert_eq!(simple.GetPatternProvider(UIA_InvokePatternId, &mut pattern), S_OK);
        assert!(!pattern.is_null());
        let retained = IInvokeProvider::from_raw(pattern);
        *snapshot.lock().unwrap() = None;
        let unavailable = HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32);
        assert_eq!(simple.GetPatternProvider(UIA_InvokePatternId, &mut pattern), unavailable);
        assert!(pattern.is_null());
        assert_eq!(retained.Invoke().unwrap_err().code(), unavailable);
        assert_eq!((child.vtable().SetFocus)(child.as_raw()), unavailable);
    }
}

#[cfg(test)]
#[test]
fn tray_fragment_follows_descriptor_order_and_rejects_retired_commands() {
    use crate::ui::{settings::Language, tray_menu::{TrayAutomationItem, items}};
    use windows::Win32::UI::Accessibility::{NavigateDirection_FirstChild, NavigateDirection_NextSibling, UIA_MenuItemControlTypeId};
    let snapshot = Arc::new(Mutex::new(Some(items(Language(false)).map(|item| TrayAutomationItem {
        item, focused: false, bounds: Default::default(),
    }))));
    let items = Items::Tray(snapshot.clone(), 12);
    let first = items.navigate(SettingsNode::Root, NavigateDirection_FirstChild).unwrap();
    let second = items.navigate(first, NavigateDirection_NextSibling).unwrap();
    for (node, name) in [(first, "Settings"), (second, "Exit")] {
        let properties = items.properties(node, true).unwrap();
        assert_eq!(properties.name, name);
        assert_eq!(properties.role, UIA_MenuItemControlTypeId);
        assert!(!properties.has_keyboard_focus);
    }
    let lifetime = Arc::new(());
    let child: IInvokeProvider = SettingsChild {
        root: window_provider(HWND(null_mut()), &lifetime, ElementProperties {
            name: "Highlight", automation_id: None, role: UIA_WindowControlTypeId,
            enabled: true, keyboard_focusable: false, has_keyboard_focus: false, selected: None,
        }).unwrap().cast().unwrap(),
        hwnd: 0, lifetime: Arc::downgrade(&lifetime),
        thread_id: unsafe { GetCurrentThreadId() }, node: first, buttons: items,
    }.into();
    *snapshot.lock().unwrap() = None;
    assert!(Items::Tray(snapshot, 12).properties(first, true).is_none());
    // SAFETY: Direct invocation of an owned COM interface on its creating thread.
    assert_eq!(unsafe { child.Invoke() }.unwrap_err().code(), HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32));
}

#[cfg(test)]
#[test]
fn child_navigation_returns_original_root_and_respects_revocation() {
    use crate::ui::settings::{AutomationButton, FolderButton, FolderCommand, Language};
    use windows::Win32::UI::Accessibility::{NavigateDirection_FirstChild, NavigateDirection_LastChild, NavigateDirection_Parent};
    let lifetime = Arc::new(());
    let snapshot = |busy| SettingsButtons::new([
        AutomationButton { presentation: FolderCommand::Choose.presentation(Language(false), false, busy), command: Some(FolderCommand::Choose), focused: false, bounds: Default::default() },
        AutomationButton { presentation: FolderCommand::Disable.presentation(Language(false), false, false), command: Some(FolderCommand::Disable), focused: false, bounds: Default::default() },
        AutomationButton { presentation: FolderButton { id: "delete-drafts-disabled", name: "Delete all drafts", enabled: false }, command: None, focused: false, bounds: Default::default() },
    ]);
    let buttons = Arc::new(Mutex::new(Some(snapshot(false))));
    let simple = window_provider_with_buttons(HWND(null_mut()), &lifetime, ElementProperties {
        name: "Settings", automation_id: None, role: UIA_WindowControlTypeId,
        enabled: true, keyboard_focusable: false, has_keyboard_focus: false, selected: None,
    }, Some(Items::Settings(buttons.clone()))).unwrap();
    let root: FragmentAbi = simple.cast().unwrap();
    let navigate = |source: &FragmentAbi, direction, output: &mut *mut c_void| {
        // SAFETY: The source interface and output storage are live.
        unsafe { (source.vtable().Navigate)(source.as_raw(), direction, output) }
    };
    let mut result = null_mut();
    assert_eq!(navigate(&root, NavigateDirection_FirstChild, &mut result), S_OK);
    assert!(!result.is_null());
    // SAFETY: Navigate transferred a non-null FragmentAbi reference.
    let child = unsafe { FragmentAbi::from_raw(result) };
    assert_eq!(navigate(&child, NavigateDirection_Parent, &mut result), S_OK);
    assert!(!result.is_null());
    // SAFETY: The parent query transferred another owned FragmentAbi reference.
    let parent = unsafe { FragmentAbi::from_raw(result) };
    let expected: IUnknown = root.cast().unwrap();
    let actual: IUnknown = parent.cast().unwrap();
    assert_eq!(actual.as_raw(), expected.as_raw());
    use windows::Win32::{System::Variant::VT_BOOL, UI::Accessibility::UIA_IsEnabledPropertyId};
    let simple: ProviderAbi = child.cast().unwrap();
    let is_enabled = || {
        let mut value = VARIANT::default();
        // SAFETY: The interface and out storage are live; read VT_BOOL only after checking the tag.
        unsafe {
            assert_eq!(simple.GetPropertyValue(UIA_IsEnabledPropertyId, &mut value), S_OK);
            assert_eq!(value.Anonymous.Anonymous.vt, VT_BOOL);
            value.Anonymous.Anonymous.Anonymous.boolVal.0
        }
    };
    assert_eq!(is_enabled(), -1);
    let mut pattern = null_mut();
    // SAFETY: The live provider transfers an owned pattern pointer on success.
    assert_eq!(unsafe { simple.GetPatternProvider(UIA_InvokePatternId, &mut pattern) }, S_OK);
    assert!(!pattern.is_null());
    // SAFETY: The requested pattern is IInvokeProvider and the caller owns this reference.
    let invoke = unsafe { IInvokeProvider::from_raw(pattern) };
    assert_eq!(navigate(&root, NavigateDirection_LastChild, &mut result), S_OK);
    assert!(!result.is_null());
    // SAFETY: Navigate returned an owned fragment for the inactive trash button.
    let trash = unsafe { FragmentAbi::from_raw(result) };
    let trash_simple: ProviderAbi = trash.cast().unwrap();
    let mut absent = std::ptr::NonNull::<c_void>::dangling().as_ptr();
    // SAFETY: The COM reference is live and the out parameter is writable.
    assert_eq!(unsafe { trash_simple.GetPatternProvider(UIA_InvokePatternId, &mut absent) }, S_OK);
    assert!(absent.is_null());
    let set_focus = || {
        // SAFETY: The child interface is live and no out parameter is required.
        unsafe { (child.vtable().SetFocus)(child.as_raw()) }
    };
    // Without a real HWND, even an enabled command cannot run or take focus.
    assert_eq!(set_focus(), HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32));
    assert_eq!(unsafe { invoke.Invoke() }.unwrap_err().code(), HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32));
    *buttons.lock().unwrap() = Some(snapshot(true));
    assert_eq!(is_enabled(), 0);
    assert_eq!(set_focus(), HRESULT(UIA_E_ELEMENTNOTENABLED as i32));
    assert_eq!(unsafe { invoke.Invoke() }.unwrap_err().code(), HRESULT(UIA_E_ELEMENTNOTENABLED as i32));
    drop(lifetime);
    assert_eq!(set_focus(), HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32));
    assert_eq!(unsafe { invoke.Invoke() }.unwrap_err().code(), HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32));
    assert_eq!(navigate(&child, NavigateDirection_Parent, &mut result), HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32));
    assert!(result.is_null());
}

#[cfg(test)]
#[test]
fn fragment_clears_runtime_id_and_bounds_after_window_revocation() {
    use std::ptr::NonNull;
    let lifetime = Arc::new(());
    // Runtime ID does not query the native HWND for the root.
    let simple = window_provider(HWND(null_mut()), &lifetime, ElementProperties {
        name: "Settings",
        automation_id: None,
        role: UIA_WindowControlTypeId,
        enabled: true,
        keyboard_focusable: false,
        has_keyboard_focus: false,
        selected: None,
    }).unwrap();
    let fragment: FragmentAbi = simple.cast().unwrap();
    use windows::Win32::UI::Accessibility::{NavigateDirection_FirstChild, NavigateDirection_Parent};
    let navigate = |direction, result: &mut *mut c_void| {
        // SAFETY: The fragment reference is live and result is writable.
        unsafe { (fragment.vtable().Navigate)(fragment.as_raw(), direction, result) }
    };
    for (direction, expected) in [(NavigateDirection_Parent, S_OK), (NavigateDirection_FirstChild, E_NOTIMPL)] {
        let mut result = NonNull::<c_void>::dangling().as_ptr();
        assert_eq!(navigate(direction, &mut result), expected);
        assert!(result.is_null());
    }
    let mut id = NonNull::<SAFEARRAY>::dangling().as_ptr();
    let get_runtime_id = |id: &mut *mut SAFEARRAY| {
        // SAFETY: The COM reference is live and the out parameter is writable.
        unsafe { (fragment.vtable().GetRuntimeId)(fragment.as_raw(), id) }
    };
    assert_eq!(get_runtime_id(&mut id), S_OK);
    assert!(id.is_null());
    let mut root = null_mut();
    // SAFETY: The interface is live and root is writable out storage.
    assert_eq!(unsafe { (fragment.vtable().FragmentRoot)(fragment.as_raw(), &mut root) }, S_OK);
    assert!(!root.is_null());
    // SAFETY: A successful call transferred one FragmentRootAbi reference.
    let root = unsafe { FragmentRootAbi::from_raw(root) };
    let root_identity: IUnknown = root.cast().unwrap();
    let simple_identity: IUnknown = simple.cast().unwrap();
    assert_eq!(root_identity.as_raw(), simple_identity.as_raw());
    drop(lifetime);
    let mut result = NonNull::<c_void>::dangling().as_ptr();
    assert_eq!(navigate(NavigateDirection_Parent, &mut result), HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32));
    assert!(result.is_null());
    id = NonNull::<SAFEARRAY>::dangling().as_ptr();
    assert_eq!(get_runtime_id(&mut id), HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32));
    assert!(id.is_null());

    let mut bounds = UiaRect { left: -75., top: -30., width: 200., height: 100. };
    // SAFETY: The COM reference and out storage remain live even though the
    // window token is revoked. The provider must reject before querying HWND.
    let status = unsafe { (fragment.vtable().BoundingRectangle)(fragment.as_raw(), &mut bounds) };
    assert_eq!(status, HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32));
    assert_eq!([bounds.left, bounds.top, bounds.width, bounds.height], [0.; 4]);
}
