use core_foundation_sys::base::CFRelease;
use security_framework::{
    base::{Error, Result},
    passwords::delete_generic_password,
};
use security_framework_sys::{
    keychain::SecKeychainFindGenericPassword, keychain_item::SecKeychainItemDelete,
};
use std::ptr;

const ERR_SEC_INVALID_OWNER_EDIT: i32 = -25244;
const ERR_SEC_PARAM: i32 = -50;

pub(super) fn delete(service: &str, account: &str) -> Result<()> {
    match delete_generic_password(service, account) {
        Err(error) if error.code() == super::ERR_SEC_ITEM_NOT_FOUND => Ok(()),
        // An item written by an older signature may reject query-based deletion.
        // The file-based Keychain can authorize deletion by its exact item handle.
        Err(error) if error.code() == ERR_SEC_INVALID_OWNER_EDIT => {
            delete_by_item(service, account)
        }
        result => result,
    }
}

fn delete_by_item(service: &str, account: &str) -> Result<()> {
    let service_len = u32::try_from(service.len()).map_err(|_| Error::from_code(ERR_SEC_PARAM))?;
    let account_len = u32::try_from(account.len()).map_err(|_| Error::from_code(ERR_SEC_PARAM))?;
    let mut item = ptr::null_mut();
    // The search uses the exact service and account. Null password outputs keep
    // the search from requesting access to the secret, and a successful search
    // returns an owned reference that must be released after deletion.
    let found = unsafe {
        SecKeychainFindGenericPassword(
            ptr::null(),
            service_len,
            service.as_ptr().cast(),
            account_len,
            account.as_ptr().cast(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut item,
        )
    };
    if found != 0 {
        return Err(Error::from_code(found));
    }
    if item.is_null() {
        return Err(Error::from_code(ERR_SEC_PARAM));
    }
    let removed = unsafe {
        let status = SecKeychainItemDelete(item);
        CFRelease(item.cast());
        status
    };
    if removed == 0 {
        Ok(())
    } else {
        Err(Error::from_code(removed))
    }
}
