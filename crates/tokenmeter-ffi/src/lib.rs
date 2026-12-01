#![expect(unsafe_code, reason = "the C ABI is raw pointers and exported symbols")]
#![allow(non_camel_case_types)]

use std::alloc::{Layout, alloc, dealloc};
use std::ffi::c_char;
use std::panic::{UnwindSafe, catch_unwind};
use std::ptr;

use tokenmeter_core::{Error, Split};

pub const TOKENMETER_OK: u32 = 0;
pub const TOKENMETER_INVALID_UTF8: u32 = 1;
pub const TOKENMETER_INVALID_ARGUMENT: u32 = 2;
pub const TOKENMETER_INTERNAL: u32 = 3;
pub const TOKENMETER_INPUT_TOO_LARGE: u32 = 4;
pub const TOKENMETER_TOKENIZATION: u32 = 5;
pub const TOKENMETER_MAX_INPUT_BYTES: usize = 1_048_576;

const _: () = assert!(TOKENMETER_MAX_INPUT_BYTES == tokenmeter_core::MAX_INPUT_BYTES);

#[repr(C)]
#[derive(Debug, Default)]
pub struct tokenmeter_groups {
    pub status: u32,
    pub tokens: u32,
    pub truncated: u32,
    pub groups: *mut u32,
    pub groups_len: usize,
}

#[cfg(target_arch = "wasm32")]
const _: () = {
    use std::mem::offset_of;

    assert!(size_of::<tokenmeter_groups>() == 20);
    assert!(align_of::<tokenmeter_groups>() == 4);
    assert!(offset_of!(tokenmeter_groups, status) == 0);
    assert!(offset_of!(tokenmeter_groups, tokens) == 4);
    assert!(offset_of!(tokenmeter_groups, truncated) == 8);
    assert!(offset_of!(tokenmeter_groups, groups) == 12);
    assert!(offset_of!(tokenmeter_groups, groups_len) == 16);
};

fn compute<T>(op: impl FnOnce() -> Result<T, Error> + UnwindSafe) -> Result<T, u32> {
    catch_unwind(op).map_err(|_| TOKENMETER_INTERNAL)?.map_err(|err| match err {
        Error::InputTooLarge => TOKENMETER_INPUT_TOO_LARGE,
        Error::Tokenization => TOKENMETER_TOKENIZATION,
        Error::Internal => TOKENMETER_INTERNAL,
    })
}

/// # Safety
/// A non-null `p` with an accepted length points to `len` readable bytes in
/// one allocation that remains valid and immutable for the borrow.
unsafe fn text<'a>(p: *const u8, len: usize) -> Result<&'a str, u32> {
    if len > TOKENMETER_MAX_INPUT_BYTES {
        return Err(TOKENMETER_INPUT_TOO_LARGE);
    }
    if len == 0 {
        return Ok("");
    }
    if p.is_null() {
        return Err(TOKENMETER_INVALID_ARGUMENT);
    }
    // SAFETY: the caller guarantees a readable allocation and the length is bounded.
    let bytes = unsafe { std::slice::from_raw_parts(p, len) };
    std::str::from_utf8(bytes).map_err(|_| TOKENMETER_INVALID_UTF8)
}

/// # Safety
/// A non-null input of accepted length is readable and unmodified for the call in one allocation.
/// A non-null `out_count` points to a writable, aligned `u32` disjoint from the input.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tokenmeter_count(input: *const u8, input_len: usize, out_count: *mut u32) -> u32 {
    if out_count.is_null() {
        return TOKENMETER_INVALID_ARGUMENT;
    }

    // SAFETY: forwarded from the caller.
    let count = unsafe { text(input, input_len) }.and_then(|text| compute(|| tokenmeter_core::count(text)));
    let (tokens, status) = match count {
        Ok(tokens) => (tokens as u32, TOKENMETER_OK),
        Err(status) => (0, status),
    };
    // SAFETY: the caller provided a non-null writable, aligned output.
    unsafe { out_count.write(tokens) };
    status
}

/// # Safety
/// A non-null input of accepted length is readable and unmodified for the call in one allocation.
/// A non-null `out` is aligned, writable, disjoint from the input, and owns no groups.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tokenmeter_split(
    input: *const u8,
    input_len: usize,
    limit: usize,
    out: *mut tokenmeter_groups,
) {
    if out.is_null() {
        return;
    }

    // SAFETY: forwarded from the caller.
    let result = unsafe { text(input, input_len) }
        .and_then(|text| compute(|| tokenmeter_core::split(text, limit).map(|split| groups(&split))));
    let descriptor = result.unwrap_or_else(|status| tokenmeter_groups { status, ..Default::default() });
    // SAFETY: the caller provided a non-null writable, aligned output.
    unsafe { out.write(descriptor) };
}

fn groups(split: &Split) -> tokenmeter_groups {
    let pairs: Box<[u32]> = split.groups.iter().flat_map(|group| [group.end as u32, group.tokens as u32]).collect();

    tokenmeter_groups {
        status: TOKENMETER_OK,
        tokens: split.tokens as u32,
        truncated: u32::from(split.truncated),
        groups: Box::into_raw(pairs).cast::<u32>(),
        groups_len: split.groups.len(),
    }
}

/// # Safety
/// A non-null `split` points to an aligned, exclusively writable descriptor from
/// `tokenmeter_split`. Its pointer and length are unchanged, and the descriptor
/// uniquely owns any non-null group allocation. Releasing it clears that ownership.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tokenmeter_split_free(split: *mut tokenmeter_groups) {
    // SAFETY: the caller passes null or a valid `tokenmeter_groups`.
    let Some(split) = (unsafe { split.as_mut() }) else { return };

    if !split.groups.is_null() {
        let pairs = ptr::slice_from_raw_parts_mut(split.groups, split.groups_len * 2);
        // SAFETY: `groups` came from `Box::into_raw` of exactly this many pairs.
        drop(unsafe { Box::from_raw(pairs) });
    }

    split.groups = ptr::null_mut();
    split.groups_len = 0;
}

#[unsafe(no_mangle)]
pub extern "C" fn tokenmeter_prepare() -> u32 {
    compute(tokenmeter_core::prepare).err().unwrap_or(TOKENMETER_OK)
}

#[unsafe(no_mangle)]
pub extern "C" fn tokenmeter_encoding() -> *const c_char {
    c"o200k_base".as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn tokenmeter_version() -> *const c_char {
    const VERSION: &std::ffi::CStr =
        match std::ffi::CStr::from_bytes_with_nul(concat!(env!("CARGO_PKG_VERSION"), "\0").as_bytes()) {
            Ok(version) => version,
            Err(_) => panic!("the version has no NUL"),
        };

    VERSION.as_ptr()
}

fn layout(len: usize) -> Option<Layout> {
    Layout::from_size_align(len, align_of::<tokenmeter_groups>()).ok().filter(|layout| layout.size() > 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn tokenmeter_alloc(len: usize) -> *mut u8 {
    match layout(len) {
        // SAFETY: the layout is valid and not zero-sized.
        Some(layout) => unsafe { alloc(layout) },
        None => ptr::null_mut(),
    }
}

/// # Safety
/// `p` is null or came from `tokenmeter_alloc(len)` and has not been released.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tokenmeter_dealloc(p: *mut u8, len: usize) {
    if !p.is_null()
        && let Some(layout) = layout(len)
    {
        // SAFETY: `p` came from `tokenmeter_alloc` with this layout.
        unsafe { dealloc(p, layout) };
    }
}

#[cfg(test)]
mod tests {
    use tokenmeter_core::Group;

    use super::*;

    #[test]
    #[cfg_attr(miri, ignore = "builds the whole o200k_base table")]
    fn splits_through_the_abi() {
        let text = "Пользователи — это наше всё.";
        let mut out = tokenmeter_groups { status: 9, ..Default::default() };

        // SAFETY: the text and `out` are valid for the call.
        unsafe { tokenmeter_split(text.as_ptr(), text.len(), 200, &raw mut out) };

        assert_eq!(out.status, TOKENMETER_OK);
        assert_eq!(out.tokens, 9);
        assert!(out.groups_len > 0);

        // SAFETY: `out` was written by `tokenmeter_split`.
        unsafe { tokenmeter_split_free(&raw mut out) };

        let mut tokens = 0;
        // SAFETY: the text and count output are valid for the call.
        assert_eq!(unsafe { tokenmeter_count(text.as_ptr(), text.len(), &raw mut tokens) }, TOKENMETER_OK);
        assert_eq!(tokens, 9);

        // SAFETY: all three inputs are valid for the call, including a null empty slice.
        unsafe {
            assert_eq!(tokenmeter_count(ptr::null(), 0, &raw mut tokens), TOKENMETER_OK);
            assert_eq!(tokens, 0);
            assert_eq!(tokenmeter_count(b"a a a".as_ptr(), 5, &raw mut tokens), TOKENMETER_OK);
            assert_eq!(tokens, 3);
            assert_eq!(tokenmeter_count([0xff].as_ptr(), 1, &raw mut tokens), TOKENMETER_INVALID_UTF8);
            assert_eq!(tokens, 0);
        }
        assert_eq!(tokenmeter_prepare(), TOKENMETER_OK);
    }

    #[test]
    fn hands_groups_over_and_takes_them_back() {
        let split = Split {
            tokens: 3,
            groups: vec![Group { end: 2, tokens: 1 }, Group { end: 5, tokens: 2 }],
            truncated: true,
        };
        let mut out = groups(&split);

        assert_eq!((out.status, out.tokens, out.truncated, out.groups_len), (TOKENMETER_OK, 3, 1, 2));
        // SAFETY: `groups` holds `groups_len` pairs.
        assert_eq!(unsafe { std::slice::from_raw_parts(out.groups, out.groups_len * 2) }, [2, 1, 5, 2]);

        // SAFETY: `out` came from `groups` and is released once; the second call sees null.
        unsafe {
            tokenmeter_split_free(&raw mut out);
            tokenmeter_split_free(&raw mut out);
            tokenmeter_split_free(ptr::null_mut());
        }

        assert!(out.groups.is_null());
        assert_eq!(out.groups_len, 0);

        let mut empty = groups(&Split { tokens: 0, groups: vec![], truncated: false });

        // SAFETY: `empty` came from `groups`.
        unsafe { tokenmeter_split_free(&raw mut empty) };
    }

    #[test]
    fn refuses_bad_input_before_tokenizing() {
        let mut out = tokenmeter_groups { status: 9, ..Default::default() };

        let mut count = 3;
        let invalid_utf8 = [0xff];
        for (input, len, expected) in [
            (invalid_utf8.as_ptr(), 1, TOKENMETER_INVALID_UTF8),
            (ptr::null(), 1, TOKENMETER_INVALID_ARGUMENT),
            (ptr::null(), TOKENMETER_MAX_INPUT_BYTES + 1, TOKENMETER_INPUT_TOO_LARGE),
        ] {
            // SAFETY: the input is null or readable, and both outputs are writable.
            let status = unsafe {
                tokenmeter_split(input, len, 200, &raw mut out);
                tokenmeter_count(input, len, &raw mut count)
            };
            assert_eq!(status, expected);
            assert_eq!(count, 0);
            assert_eq!((out.status, out.tokens, out.truncated, out.groups_len), (expected, 0, 0, 0));
            assert!(out.groups.is_null());
        }

        // SAFETY: null outputs are handled before tokenization.
        unsafe {
            tokenmeter_split(b"a".as_ptr(), 1, 200, ptr::null_mut());
            assert_eq!(tokenmeter_count(b"a".as_ptr(), 1, ptr::null_mut()), TOKENMETER_INVALID_ARGUMENT);
        }
    }

    #[test]
    fn maps_computation_failures() {
        assert_eq!(compute(|| Err::<(), _>(Error::Tokenization)), Err(TOKENMETER_TOKENIZATION));
        assert_eq!(compute::<()>(|| panic!("test unwind")), Err(TOKENMETER_INTERNAL));
    }

    #[test]
    fn allocates_an_aligned_output_descriptor() {
        let len = size_of::<tokenmeter_groups>();
        #[expect(clippy::cast_ptr_alignment, reason = "the C allocator promises descriptor alignment, tested below")]
        let p = tokenmeter_alloc(len).cast::<tokenmeter_groups>();
        assert!(!p.is_null() && p.is_aligned());
        // SAFETY: the invalid UTF-8 is readable, and the aligned allocation holds one descriptor.
        unsafe {
            tokenmeter_split([0xff].as_ptr(), 1, 200, p);
            assert_eq!((*p).status, TOKENMETER_INVALID_UTF8);
            tokenmeter_split_free(p);
            tokenmeter_dealloc(p.cast(), len);
        }
    }

    #[test]
    fn allocates_and_releases_input() {
        let p = tokenmeter_alloc(16);

        assert!(!p.is_null());
        // SAFETY: `p` holds 16 writable bytes.
        unsafe { p.write_bytes(0x61, 16) };
        // SAFETY: `p` came from `tokenmeter_alloc(16)`.
        unsafe { tokenmeter_dealloc(p, 16) };

        assert!(tokenmeter_alloc(0).is_null());
        // SAFETY: null is ignored.
        unsafe { tokenmeter_dealloc(ptr::null_mut(), 0) };
    }
}
