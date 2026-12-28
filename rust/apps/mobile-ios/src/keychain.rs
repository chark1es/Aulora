//! The keychain item that [`Vault`](crate::vault::Vault) uses. iOS encrypts it with a key
//! that the phone's own chip guards.
use std::ptr::{NonNull, null, null_mut};

use objc2_core_foundation::{CFBoolean, CFData, CFDictionary, CFRetained, CFString, CFType};
use objc2_security::{
    SecItemAdd, SecItemCopyMatching, SecItemDelete, SecItemUpdate, errSecItemNotFound,
    errSecSuccess, kSecAttrAccessible, kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
    kSecAttrAccount, kSecAttrService, kSecClass, kSecClassGenericPassword, kSecReturnData,
    kSecValueData,
};

use crate::vault::{Item, Locked};

/// Not one of 1.x, whose app this one replaces. It doesn't carry over any sign-in.
const SERVICE: &str = "dev.spwnd.aulora.accounts";
const ACCOUNT: &str = "v1";

pub struct Keychain;

type Words = CFDictionary<CFString, CFType>;

fn words(pairs: &[(&CFString, &CFType)]) -> CFRetained<Words> {
    let (keys, values): (Vec<&CFString>, Vec<&CFType>) = pairs.iter().copied().unzip();
    CFDictionary::from_slices(&keys, &values)
}

/// What names the item, and `more`.
fn item(more: &[(&CFString, &CFType)]) -> CFRetained<Words> {
    let service = CFString::from_static_str(SERVICE);
    let account = CFString::from_static_str(ACCOUNT);
    // SAFETY: constants on every iOS.
    let names: [(&CFString, &CFType); 3] = unsafe {
        [
            (kSecClass, kSecClassGenericPassword),
            (kSecAttrService, &service),
            (kSecAttrAccount, &account),
        ]
    };
    words(&[&names[..], more].concat())
}

/// Says a refusal to a Mac that started the app, as Apple's number and without anything of the
/// item.
fn succeeded(what: &str, status: i32) -> bool {
    if status != errSecSuccess {
        eprintln!("the keychain refused to {what} the sign-ins: {status}");
    }
    status == errSecSuccess
}

impl Item for Keychain {
    fn read(&self) -> Result<Option<Vec<u8>>, Locked> {
        // SAFETY: a constant on every iOS.
        let query = item(&[(unsafe { kSecReturnData }, CFBoolean::new(true))]);
        let query: &CFDictionary = (*query).as_ref();
        let mut found: *const CFType = null();
        // SAFETY: the query has the types that its keys expect, and `found` outlives the call.
        let status = unsafe { SecItemCopyMatching(query, &mut found) };
        if status == errSecItemNotFound {
            return Ok(None);
        }
        succeeded("read", status);
        let found = NonNull::new(found.cast_mut()).filter(|_| status == errSecSuccess);
        let found = found.ok_or(Locked)?;
        // SAFETY: the call returns an object that belongs to the caller.
        let found = unsafe { CFRetained::from_raw(found) };
        let data = found.downcast::<CFData>().map_err(|_| Locked)?;
        Ok(Some(data.to_vec()))
    }

    fn write(&self, data: &[u8]) -> bool {
        let data = CFData::from_bytes(data);
        // Readable once someone has unlocked the phone after a restart, so that a notice can
        // be shown while it is locked. Never on another phone.
        // SAFETY: constants on every iOS.
        let values: [(&CFString, &CFType); 2] = unsafe {
            [
                (kSecValueData, &data),
                (
                    kSecAttrAccessible,
                    kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
                ),
            ]
        };
        let (query, change) = (item(&[]), words(&values));
        // SAFETY: both have the types that their keys expect.
        let status = unsafe { SecItemUpdate((*query).as_ref(), (*change).as_ref()) };
        if status != errSecItemNotFound {
            return succeeded("change", status);
        }
        let new = item(&values);
        // SAFETY: the same, and nobody wants the item back.
        let status = unsafe { SecItemAdd((*new).as_ref(), null_mut()) };
        succeeded("add", status)
    }

    fn delete(&self) -> bool {
        let query = item(&[]);
        // SAFETY: the query has the types that its keys expect.
        let status = unsafe { SecItemDelete((*query).as_ref()) };
        status == errSecItemNotFound || succeeded("delete", status)
    }
}
