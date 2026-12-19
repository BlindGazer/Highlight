//! Navigation and item metadata for virtual GPUI fragments; HWND navigation stays with UIA.
use windows::{
    Win32::{
        Foundation::E_OUTOFMEMORY,
        System::{Com::SAFEARRAY, Ole::{SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement}, Variant::VT_I4},
        UI::Accessibility::{
            NavigateDirection, NavigateDirection_FirstChild, NavigateDirection_LastChild,
            NavigateDirection_NextSibling, NavigateDirection_Parent, NavigateDirection_PreviousSibling,
            UiaAppendRuntimeId,
        },
    },
    core::Result,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsNode {
    Root,
    ChooseFolder,
    DisableFolder,
    DeleteDrafts,
    Capture(u8),
    TraySettings,
    TrayExit,
    // GPUI descriptor index within one ink menu or its separate buttons HWND.
    InkItem(u8),
}

impl SettingsNode {
    /// On success the caller owns the array, or receives null for the HWND root.
    pub(super) fn runtime_id(self) -> Result<*mut SAFEARRAY> {
        let child_id: i32 = match self {
            Self::Root => return Ok(std::ptr::null_mut()),
            Self::ChooseFolder => 1,
            Self::DisableFolder => 2,
            Self::DeleteDrafts => 3,
            Self::TraySettings => 4,
            Self::TrayExit => 5,
            Self::InkItem(index) => 6 + i32::from(index),
            Self::Capture(index) => 262 + i32::from(index),
        };
        // SAFETY: Allocate a one-dimensional, zero-based array of two VT_I4 values.
        let array = unsafe { SafeArrayCreateVector(VT_I4, 0, 2) };
        if array.is_null() {
            return Err(E_OUTOFMEMORY.into());
        }
        for (index, value) in [(0i32, UiaAppendRuntimeId as i32), (1, child_id)] {
            // SAFETY: Both indices are in range, and the array copies an i32 at each address.
            if let Err(error) = unsafe { SafeArrayPutElement(array, &index, (&value as *const i32).cast()) } {
                // SAFETY: This scalar array is unlocked and still solely owned here.
                let _ = unsafe { SafeArrayDestroy(array) };
                return Err(error);
            }
        }
        Ok(array)
    }

    pub(super) const TRAY_CHILDREN: [Self; 2] = [Self::TraySettings, Self::TrayExit];

    pub(super) fn navigate_tray(self, direction: NavigateDirection) -> Option<Self> {
        use SettingsNode::*;
        match (self, direction) {
            (Root, NavigateDirection_FirstChild) => Some(TraySettings),
            (Root, NavigateDirection_LastChild) => Some(TrayExit),
            (TraySettings | TrayExit, NavigateDirection_Parent) => Some(Root),
            (TraySettings, NavigateDirection_NextSibling) => Some(TrayExit),
            (TrayExit, NavigateDirection_PreviousSibling) => Some(TraySettings),
            _ => None,
        }
    }

    pub(super) fn navigate(self, direction: NavigateDirection) -> Option<Self> {
        use SettingsNode::*;
        match (self, direction) {
            (Root, NavigateDirection_FirstChild) => Some(ChooseFolder),
            (Root, NavigateDirection_LastChild) => Some(DeleteDrafts),
            (ChooseFolder | DisableFolder | DeleteDrafts, NavigateDirection_Parent) => Some(Root),
            (ChooseFolder, NavigateDirection_NextSibling) | (DeleteDrafts, NavigateDirection_PreviousSibling) => Some(DisableFolder),
            (DisableFolder, NavigateDirection_PreviousSibling) => Some(ChooseFolder),
            (DisableFolder, NavigateDirection_NextSibling) => Some(DeleteDrafts),
            _ => None,
        }
    }
}

impl SettingsNode {
    pub(super) fn ink_children(len: usize) -> impl Iterator<Item = Self> {
        (0..len).map_while(|index| u8::try_from(index).ok().map(Self::InkItem))
    }

    pub(super) fn navigate_ink(self, len: usize, direction: NavigateDirection) -> Option<Self> {
        let len = len.min(usize::from(u8::MAX) + 1);
        let child = |index: usize| (index < len).then(|| Self::InkItem(index as u8));
        match (self, direction) {
            (Self::Root, NavigateDirection_FirstChild) => child(0),
            (Self::Root, NavigateDirection_LastChild) => len.checked_sub(1).and_then(child),
            (Self::InkItem(index), direction) if usize::from(index) < len => match direction {
                NavigateDirection_Parent => Some(Self::Root),
                NavigateDirection_NextSibling => child(usize::from(index) + 1),
                NavigateDirection_PreviousSibling => usize::from(index).checked_sub(1).and_then(child),
                _ => None,
            },
            _ => None,
        }
    }
}

use crate::ui::{automation_geometry::AutomationRect, settings::{AutomationButton, FolderCommand}};
use super::uia_properties::ElementProperties;
use windows::Win32::UI::Accessibility::UIA_ButtonControlTypeId;

pub(super) struct SettingsButtons([AutomationButton; 3], Option<crate::ui::settings::CaptureSnapshot>);

impl SettingsButtons {
    pub(super) fn new(buttons: [AutomationButton; 3]) -> Self {
        Self(buttons, None)
    }

    pub(super) fn with_capture(mut self, capture: Option<crate::ui::settings::CaptureSnapshot>) -> Self {
        self.1 = capture;
        self
    }

    pub(super) fn capture_state(&self) -> Option<i32> { self.1.as_ref().map(|card| card.state) }

    pub(super) fn focused_node(&self, native_focus: bool) -> Option<SettingsNode> {
        if let Some(retry) = self.1.as_ref().and_then(|card| card.focused) {
            let node = SettingsNode::Capture(if retry { 2 } else { 0 });
            if self.properties(node, native_focus).is_some_and(|p| p.has_keyboard_focus) { return Some(node); }
        }
        [SettingsNode::ChooseFolder, SettingsNode::DisableFolder].into_iter().find(|&node| {
            self.properties(node, native_focus).is_some_and(|p| p.has_keyboard_focus)
        })
    }

    fn button(&self, node: SettingsNode) -> Option<&AutomationButton> {
        self.0.iter().find(|button| {
            // Keep the disabled, commandless clear button visible to automation too.
            matches!((node, button.command),
                (SettingsNode::ChooseFolder, Some(FolderCommand::Choose))
                | (SettingsNode::DisableFolder, Some(FolderCommand::Disable))
                | (SettingsNode::DeleteDrafts, None | Some(FolderCommand::RequestClear)))
        })
    }

    pub(super) fn bounds(&self, node: SettingsNode) -> Option<AutomationRect> {
        if let SettingsNode::Capture(index) = node {
            self.properties(node, false)?;
            return *self.1.as_ref()?.bounds.get(usize::from(index))?.lock().ok()?;
        }
        *self.button(node)?.bounds.lock().ok()?
    }

    pub(super) fn properties(&self, node: SettingsNode, native_focus: bool) -> Option<ElementProperties<'static>> {
        if let SettingsNode::Capture(index) = node {
            use windows::Win32::UI::Accessibility::{UIA_CheckBoxControlTypeId, UIA_TextControlTypeId};
            let card = self.1.as_ref()?;
            let (name, id, role, interactive) = match index {
                0 => (card.toggle, "capture-toggle", UIA_CheckBoxControlTypeId, true),
                1 => (card.message, "capture-message", UIA_TextControlTypeId, false),
                2 => (card.retry?, "capture-retry", UIA_ButtonControlTypeId, true),
                _ => return None,
            };
            return Some(ElementProperties { name, automation_id: Some(id), role,
                enabled: !interactive || card.enabled, keyboard_focusable: interactive,
                has_keyboard_focus: native_focus && interactive && card.focused == Some(index == 2), selected: None });
        }
        let button = self.button(node)?;
        let presentation = &button.presentation;
        let interactive = presentation.enabled && button.command.is_some();
        Some(ElementProperties {
            name: presentation.name,
            automation_id: Some(presentation.id),
            role: UIA_ButtonControlTypeId,
            enabled: interactive,
            keyboard_focusable: interactive,
            has_keyboard_focus: interactive && native_focus && button.focused,
            selected: None,
        })
    }
}

#[cfg(test)]
#[test]
fn settings_properties_follow_command_identity_and_both_focus_layers() {
    use crate::ui::settings::{FolderButton, Language};
    let language = Language(false);
    let buttons = SettingsButtons::new([
        AutomationButton { presentation: FolderButton { id: "delete-drafts-disabled", name: "Delete all drafts", enabled: false }, command: None, focused: false, bounds: Default::default() },
        AutomationButton { presentation: FolderCommand::Disable.presentation(language, false, false), command: Some(FolderCommand::Disable), focused: false, bounds: Default::default() },
        AutomationButton { presentation: FolderCommand::Choose.presentation(language, false, false), command: Some(FolderCommand::Choose), focused: true, bounds: Default::default() },
    ]);
    let choose = buttons.properties(SettingsNode::ChooseFolder, true).unwrap();
    assert_eq!(choose.name, "Choose folder");
    assert!(choose.enabled && choose.keyboard_focusable && choose.has_keyboard_focus);
    assert_eq!(buttons.focused_node(true), Some(SettingsNode::ChooseFolder));
    assert_eq!(buttons.focused_node(false), None);
    assert!(!buttons.properties(SettingsNode::ChooseFolder, false).unwrap().has_keyboard_focus);
    for node in [SettingsNode::DisableFolder, SettingsNode::DeleteDrafts] {
        let disabled = buttons.properties(node, true).unwrap();
        assert!(!disabled.enabled && !disabled.keyboard_focusable && !disabled.has_keyboard_focus);
    }
    assert!(buttons.properties(SettingsNode::Root, true).is_none());

    // The retained snapshot sees new paint bounds and subsequent full clipping.
    let choose_bounds = &buttons.button(SettingsNode::ChooseFolder).unwrap().bounds;
    assert_eq!(buttons.bounds(SettingsNode::ChooseFolder), None);
    let painted = AutomationRect { edges: [12., 30., 62., 54.], client_size: [516., 350.], dpi: 96. };
    *choose_bounds.lock().unwrap() = Some(painted);
    assert_eq!(buttons.bounds(SettingsNode::ChooseFolder), Some(painted));
    assert_eq!(buttons.bounds(SettingsNode::DisableFolder), None);
    *choose_bounds.lock().unwrap() = None;
    assert_eq!(buttons.bounds(SettingsNode::ChooseFolder), None);
}

#[cfg(test)]
#[test]
fn settings_runtime_ids_are_stable_and_scoped_to_the_hwnd() {
    use windows::Win32::System::Ole::SafeArrayGetElement;
    use SettingsNode::*;
    assert!(Root.runtime_id().unwrap().is_null());
    for (node, id) in [(ChooseFolder, 1), (DisableFolder, 2), (DeleteDrafts, 3)] {
        let array = node.runtime_id().unwrap();
        assert!(!array.is_null());
        let mut values = [0i32; 2];
        // SAFETY: Each call copies one VT_I4 into a distinct writable i32.
        let reads = unsafe {
            [SafeArrayGetElement(array, &0, (&mut values[0] as *mut i32).cast()),
             SafeArrayGetElement(array, &1, (&mut values[1] as *mut i32).cast())]
        };
        // SAFETY: The test owns this unlocked array; destroy before asserting values.
        unsafe { SafeArrayDestroy(array) }.unwrap();
        for read in reads { read.unwrap(); }
        assert_eq!(values, [UiaAppendRuntimeId as i32, id]);
    }
}

#[cfg(test)]
#[test]
fn toolbar_fragment_walks_back_to_first_without_wrapping() {
    let len = 9;
    let root = SettingsNode::Root;
    let mut current = root.navigate_ink(len, NavigateDirection_LastChild);
    for index in (0..9).rev() {
        let node = current.unwrap();
        assert_eq!(node, SettingsNode::InkItem(index));
        assert_eq!(node.navigate_ink(len, NavigateDirection_Parent), Some(root));
        current = node.navigate_ink(len, NavigateDirection_PreviousSibling);
    }
    assert!(current.is_none());
    assert_eq!(root.navigate_ink(0, NavigateDirection_FirstChild), None);
}

#[cfg(test)]
#[test]
fn settings_fragment_can_be_walked_in_both_directions() {
    use SettingsNode::*;
    let children = [ChooseFolder, DisableFolder, DeleteDrafts];
    assert_eq!(Root.navigate(NavigateDirection_FirstChild), children.first().copied());
    assert_eq!(Root.navigate(NavigateDirection_LastChild), children.last().copied());
    for (index, child) in children.into_iter().enumerate() {
        assert_eq!(child.navigate(NavigateDirection_Parent), Some(Root));
        assert_eq!(child.navigate(NavigateDirection_NextSibling), children.get(index + 1).copied());
        assert_eq!(child.navigate(NavigateDirection_PreviousSibling), index.checked_sub(1).map(|previous| children[previous]));
        assert_eq!(child.navigate(NavigateDirection_FirstChild), None);
        assert_eq!(child.navigate(NavigateDirection_LastChild), None);
    }
    for direction in [NavigateDirection_Parent, NavigateDirection_PreviousSibling, NavigateDirection_NextSibling, NavigateDirection(i32::MAX)] {
        assert_eq!(Root.navigate(direction), None);
    }
}
