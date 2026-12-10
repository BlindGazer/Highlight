//! UIA fragment interfaces with explicit nullable COM out parameters.
use std::{ffi::c_void, mem::{align_of, offset_of, size_of}};
use windows::{
    Win32::{
        System::Com::SAFEARRAY,
        UI::Accessibility::{
            IRawElementProviderFragment_Vtbl, IRawElementProviderFragmentRoot_Vtbl,
            NavigateDirection, UiaRect,
        },
    },
    core::{HRESULT, IUnknown, IUnknown_Vtbl},
};
use windows_core::interface;

#[interface("f7063da8-8359-439c-9297-bbc5299a7d87")]
pub(super) unsafe trait FragmentAbi: IUnknown {
    fn Navigate(&self, direction: NavigateDirection, value: *mut *mut c_void) -> HRESULT;
    fn GetRuntimeId(&self, value: *mut *mut SAFEARRAY) -> HRESULT;
    fn BoundingRectangle(&self, value: *mut UiaRect) -> HRESULT;
    fn GetEmbeddedFragmentRoots(&self, value: *mut *mut SAFEARRAY) -> HRESULT;
    fn SetFocus(&self) -> HRESULT;
    fn FragmentRoot(&self, value: *mut *mut c_void) -> HRESULT;
}

#[interface("620ce2a5-ab8f-40a9-86cb-de3c75599b58")]
pub(super) unsafe trait FragmentRootAbi: IUnknown {
    fn ElementProviderFromPoint(&self, x: f64, y: f64, value: *mut *mut c_void) -> HRESULT;
    fn GetFocus(&self, value: *mut *mut c_void) -> HRESULT;
}

// Both ABI projections use the same SDK interfaces. Fail compilation if a
// binding or macro update changes size, alignment, slot order, or signatures.
macro_rules! check_slots {
    ($local:ty, $sdk:ty; $($method:ident),+ $(,)?) => {
        const _: () = {
            assert!(size_of::<$local>() == size_of::<$sdk>());
            assert!(align_of::<$local>() == align_of::<$sdk>());
            assert!(offset_of!($local, base__) == offset_of!($sdk, base__));
            $(assert!(offset_of!($local, $method) == offset_of!($sdk, $method));)+
        };
        // Compare the slot types, not just their positions.
        const _: fn(&$local, &$sdk) = |local, sdk| {
            fn same<T>(_: T, _: T) {}
            same(local.base__.AddRef, sdk.base__.AddRef);
            $(same(local.$method, sdk.$method);)+
        };
    };
}

check_slots!(FragmentAbi_Vtbl, IRawElementProviderFragment_Vtbl;
    Navigate, GetRuntimeId, BoundingRectangle, GetEmbeddedFragmentRoots, SetFocus, FragmentRoot);
check_slots!(FragmentRootAbi_Vtbl, IRawElementProviderFragmentRoot_Vtbl;
    ElementProviderFromPoint, GetFocus);
