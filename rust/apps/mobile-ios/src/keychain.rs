//! The items in the keychain: the sign-ins for [`Vault`](crate::vault::Vault), and a key for
//! each account's store. iOS encrypts them with a key that the phone's own chip guards.
use std::ptr::{NonNull, null, null_mut};

use aulora_storage::{KeyError, SecretVault};
use objc2_core_foundation::{CFBoolean, CFData, CFDictionary, CFRetained, CFString, CFType};
use objc2_security::{
    SecItemAdd, SecItemCopyMatching, SecItemDelete, SecItemUpdate, errSecItemNotFound,
    errSecSuccess, kSecAttrAccessGroup, kSecAttrAccessible,
    kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly, kSecAttrAccount, kSecAttrService, kSecClass,
    kSecClassGenericPassword, kSecReturnData, kSecValueData,
};
use zeroize::Zeroizing;

use crate::{
    shared,
    vault::{Item, Locked},
};

/// Not one of 1.x, whose app this one replaces. It doesn't carry over any sign-in.
const SERVICE: &str = "dev.spwnd.aulora.accounts";
const ACCOUNT: &str = "v1";
const STORES: &str = "dev.spwnd.aulora.stores";

/// The sign-ins. With the group in the owner's profile, the process for pushes can read them too.
/// It gets nothing else: the keys of the stores stay with the app.
pub struct Keychain;

/// The keys of the accounts' stores, each under its store's name. If someone deletes the app,
/// iOS keeps them, and the data that they open is gone.
pub struct StoreSecrets;

type Words = CFDictionary<CFString, CFType>;

fn words(pairs: &[(&CFString, &CFType)]) -> CFRetained<Words> {
    let (keys, values): (Vec<&CFString>, Vec<&CFType>) = pairs.iter().copied().unzip();
    CFDictionary::from_slices(&keys, &values)
}

/// What names the item, and `more`.
fn item(service: &str, account: &str, more: &[(&CFString, &CFType)]) -> CFRetained<Words> {
    let service = CFString::from_str(service);
    let account = CFString::from_str(account);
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
        eprintln!("the keychain refused to {what} an item: {status}");
    }
    status == errSecSuccess
}

fn read(service: &str, account: &str) -> Result<Option<Vec<u8>>, Locked> {
    // SAFETY: a constant on every iOS.
    let query = item(
        service,
        account,
        &[(unsafe { kSecReturnData }, CFBoolean::new(true))],
    );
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

/// In the `group`, if there is one, and otherwise among what only the app can read.
fn write(service: &str, account: &str, group: Option<&str>, data: &[u8]) -> bool {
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
    let group = group.map(CFString::from_str);
    // SAFETY: a constant on every iOS.
    let group = group
        .as_deref()
        .map(|group| (unsafe { kSecAttrAccessGroup }, &**group));
    let group: Vec<(&CFString, &CFType)> = group.into_iter().collect();
    let (query, change) = (item(service, account, &group), words(&values));
    // SAFETY: both have the types that their keys expect.
    let status = unsafe { SecItemUpdate((*query).as_ref(), (*change).as_ref()) };
    if status != errSecItemNotFound {
        return succeeded("change", status);
    }
    if !group.is_empty() {
        // An earlier build without the group left it where the other process can't read it.
        delete(service, account);
    }
    let new = item(service, account, &[&values[..], &group].concat());
    // SAFETY: the same, and nobody wants the item back.
    let status = unsafe { SecItemAdd((*new).as_ref(), null_mut()) };
    succeeded("add", status)
}

fn delete(service: &str, account: &str) -> bool {
    let query = item(service, account, &[]);
    // SAFETY: the query has the types that its keys expect.
    let status = unsafe { SecItemDelete((*query).as_ref()) };
    status == errSecItemNotFound || succeeded("delete", status)
}

impl Item for Keychain {
    fn read(&self) -> Result<Option<Vec<u8>>, Locked> {
        read(SERVICE, ACCOUNT)
    }

    fn write(&self, data: &[u8]) -> bool {
        let group = shared::folder().map(|_| shared::GROUP);
        write(SERVICE, ACCOUNT, group, data)
    }

    fn delete(&self) -> bool {
        delete(SERVICE, ACCOUNT)
    }
}

fn refused(what: &str) -> KeyError {
    KeyError::Unavailable(format!("the keychain refused to {what} the key"))
}

impl SecretVault for StoreSecrets {
    fn read(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyError> {
        let found = read(STORES, name).map_err(|Locked| refused("read"))?;
        Ok(found.map(Zeroizing::new))
    }

    fn write(&self, name: &str, secret: &[u8]) -> Result<(), KeyError> {
        let written = write(STORES, name, None, secret);
        written.then_some(()).ok_or_else(|| refused("write"))
    }

    fn delete(&self, name: &str) -> Result<(), KeyError> {
        let deleted = delete(STORES, name);
        deleted.then_some(()).ok_or_else(|| refused("delete"))
    }
}
