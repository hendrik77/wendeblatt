//! The macOS login Keychain as a [`SecretStore`] (ADR 0010, spec 10.1).
//!
//! One generic-password item per server: service `io.github.hendrik77.wendeblatt`,
//! account `paperless:<server-name>`. The file-based login keychain is used, so a bare
//! CLI needs no entitlements. A locked keychain, a denied prompt or a missing default
//! keychain is exit 40 with a hint.

use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password_options,
};
use security_framework::passwords_options::PasswordOptions;
use wendeblatt_core::Secret;
use wendeblatt_paperless::{KEYCHAIN_SERVICE, SecretError, SecretStore, account_for};

/// `errSecItemNotFound`.
const ITEM_NOT_FOUND: i32 = -25300;
/// `errSecAuthFailed`, `errSecInteractionNotAllowed`, `errSecUserCanceled`,
/// `errSecNoDefaultKeychain`, `errSecInvalidKeychain` (locked or no usable keychain).
const DENIED: [i32; 5] = [-25293, -25308, -128, -25307, -25295];

/// The Keychain item label, for example `Wendeblatt - Paperless home`.
fn label_for(server: &str) -> String {
    format!("Wendeblatt - Paperless {server}")
}

/// The login Keychain.
pub(crate) struct KeychainStore;

fn map(e: security_framework::base::Error) -> SecretError {
    let code = e.code();
    if DENIED.contains(&code) {
        SecretError::Denied(format!("Keychain error {code}"))
    } else {
        SecretError::Backend(format!("Keychain error {code}"))
    }
}

impl SecretStore for KeychainStore {
    fn describe(&self) -> &'static str {
        "macOS login Keychain"
    }

    fn get(&self, server: &str) -> Result<Option<Secret>, SecretError> {
        match get_generic_password(KEYCHAIN_SERVICE, &account_for(server)) {
            Ok(bytes) => String::from_utf8(bytes)
                .map(|t| Some(Secret::new(t)))
                .map_err(|_| SecretError::Backend("the stored token is not text".into())),
            Err(e) if e.code() == ITEM_NOT_FOUND => Ok(None),
            Err(e) => Err(map(e)),
        }
    }

    fn set(&self, server: &str, token: &Secret) -> Result<(), SecretError> {
        let store = || {
            let mut options = PasswordOptions::new_generic_password(
                KEYCHAIN_SERVICE,
                &account_for(server),
            );
            // Shown in Keychain Access instead of the bare service name.
            options.set_label(&label_for(server));
            set_generic_password_options(token.expose().as_bytes(), options)
        };
        match store() {
            // An item written without a label (an older build) does not match the
            // labelled update query: replace it.
            Err(e) if e.code() == ITEM_NOT_FOUND => {
                self.delete(server)?;
                store().map_err(map)
            }
            other => other.map_err(map),
        }
    }

    fn delete(&self, server: &str) -> Result<(), SecretError> {
        match delete_generic_password(KEYCHAIN_SERVICE, &account_for(server)) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == ITEM_NOT_FOUND => Ok(()),
            Err(e) => Err(map(e)),
        }
    }
}
