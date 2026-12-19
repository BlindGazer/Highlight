//! Automation property values transferred to the Windows UIA caller.
use std::mem::ManuallyDrop;

use windows::{
    Win32::{
        Foundation::{E_OUTOFMEMORY, SysAllocStringLen},
        System::Variant::{VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VARENUM, VT_BOOL, VT_BSTR, VT_I4},
        UI::Accessibility::{
            UIA_CONTROLTYPE_ID, UIA_PROPERTY_ID, UIA_AutomationIdPropertyId, UIA_ControlTypePropertyId,
            UIA_HasKeyboardFocusPropertyId, UIA_IsEnabledPropertyId, UIA_IsKeyboardFocusablePropertyId,
            UIA_NamePropertyId, UIA_SelectionItemIsSelectedPropertyId,
        },
    },
    core::{BSTR, Result},
};

/// One snapshot of a GPUI element; `selected` is only set on selection items.
pub(super) struct ElementProperties<'a> {
    pub(super) name: &'a str,
    pub(super) automation_id: Option<&'a str>,
    pub(super) role: UIA_CONTROLTYPE_ID,
    pub(super) enabled: bool,
    pub(super) keyboard_focusable: bool,
    pub(super) has_keyboard_focus: bool,
    pub(super) selected: Option<bool>,
}

impl ElementProperties<'_> {
    pub(super) fn value(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        match property {
            UIA_NamePropertyId => name(self.name),
            UIA_AutomationIdPropertyId => self.automation_id.map_or_else(|| Ok(VARIANT::default()), name),
            UIA_ControlTypePropertyId => Ok(integer(self.role.0)),
            UIA_IsEnabledPropertyId => Ok(flag(self.enabled)),
            UIA_IsKeyboardFocusablePropertyId => Ok(flag(self.keyboard_focusable)),
            UIA_HasKeyboardFocusPropertyId => Ok(flag(self.has_keyboard_focus)),
            UIA_SelectionItemIsSelectedPropertyId => Ok(self.selected.map(flag).unwrap_or_default()),
            _ => Ok(VARIANT::default()),
        }
    }
}

fn scalar(vt: VARENUM, value: VARIANT_0_0_0) -> VARIANT {
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                vt,
                Anonymous: value,
                ..Default::default()
            }),
        },
    }
}

// These values have no Rust destructor. Once returned through a provider's
// GetPropertyValue, the UIA caller owns them and is responsible for VariantClear.
pub(super) fn name(value: &str) -> Result<VARIANT> {
    let utf16_len = value.encode_utf16().count();
    // The BSTR byte length is stored in a u32 prefix.
    if utf16_len > (u32::MAX as usize / 2) {
        return Err(E_OUTOFMEMORY.into());
    }
    let text = if utf16_len == 0 {
        BSTR::new()
    } else {
        let mut wide = Vec::new();
        wide.try_reserve_exact(utf16_len).map_err(|_| E_OUTOFMEMORY)?;
        wide.extend(value.encode_utf16());
        // SAFETY: The slice has the checked length and stays live during the copy.
        let text = unsafe { SysAllocStringLen(Some(&wide)) };
        if text.is_empty() {
            return Err(E_OUTOFMEMORY.into());
        }
        text
    };
    Ok(scalar(VT_BSTR, VARIANT_0_0_0 { bstrVal: ManuallyDrop::new(text) }))
}

pub(super) fn integer(value: i32) -> VARIANT {
    scalar(VT_I4, VARIANT_0_0_0 { lVal: value })
}

pub(super) fn flag(value: bool) -> VARIANT {
    scalar(VT_BOOL, VARIANT_0_0_0 { boolVal: value.into() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::{
        System::Variant::{VT_EMPTY, VariantClear},
        UI::Accessibility::UIA_MenuItemControlTypeId,
    };

    #[test]
    fn property_values_keep_automation_types_and_selection_applicability() {
        let mut item = ElementProperties {
            name: "Настройки",
            automation_id: None,
            role: UIA_MenuItemControlTypeId,
            enabled: true,
            keyboard_focusable: true,
            has_keyboard_focus: false,
            selected: None,
        };
        let mut label = item.value(UIA_NamePropertyId).unwrap();
        // SAFETY: The constructor initializes the VARIANT header. Only read
        // the BSTR arm once its discriminator has been checked.
        let (tag, text) = unsafe {
            let inner = &*label.Anonymous.Anonymous;
            let text = (inner.vt == VT_BSTR).then(|| inner.Anonymous.bstrVal.to_string());
            (inner.vt, text)
        };
        // SAFETY: The test is the sole owner of this returned VARIANT.
        unsafe { VariantClear(&mut label) }.unwrap();
        assert_eq!(tag, VT_BSTR);
        assert_eq!(text.as_deref(), Some("Настройки"));
        let role = item.value(UIA_ControlTypePropertyId).unwrap();
        // SAFETY: The header is initialized; check the discriminator before the payload.
        unsafe {
            assert_eq!(role.Anonymous.Anonymous.vt, VT_I4);
            assert_eq!(role.Anonymous.Anonymous.Anonymous.lVal, UIA_MenuItemControlTypeId.0);
        }
        for property in [UIA_AutomationIdPropertyId, UIA_SelectionItemIsSelectedPropertyId] {
            let empty = item.value(property).unwrap();
            // SAFETY: Only the initialized discriminator is read.
            assert_eq!(unsafe { empty.Anonymous.Anonymous.vt }, VT_EMPTY);
        }
        for selected in [false, true] {
            item.selected = Some(selected);
            let value = item.value(UIA_SelectionItemIsSelectedPropertyId).unwrap();
            // SAFETY: The header is initialized; check the discriminator before the payload.
            unsafe {
                assert_eq!(value.Anonymous.Anonymous.vt, VT_BOOL);
                assert_eq!(value.Anonymous.Anonymous.Anonymous.boolVal.0, if selected { -1 } else { 0 });
            }
        }
    }
}
