use airhand_link::console::{UnlockCredential, UnlockOptions, UnlockVault, UnlockVaultRequest};
use airhand_proto::session::{UnlockMethod, UnlockSecret};
use anyhow::{Result, ensure};
use sha2::{Digest, Sha256};

#[tauri::command]
pub async fn saved_device_unlock(
    code: String,
    host_key: String,
    change: bool,
    password: Option<UnlockSecret>,
    options: Option<UnlockOptions>,
    expected_user_id: Option<String>,
) -> Result<Option<UnlockOptions>, String> {
    let _guard = crate::ACCOUNT_SYNC_GATE.lock().await;
    tokio::task::spawn_blocking(move || {
        let owner = current_owner()?;
        ensure!(owner == expected_user_id, "account changed");
        let devices = match &owner {
            Some(id) => crate::devices::load_for_account(id),
            None => crate::devices::load(),
        };
        let host_key = host_key.to_ascii_lowercase();
        let allowed = devices.iter().any(|device| {
            device.code == code
                && device
                    .host_key
                    .as_ref()
                    .is_some_and(|key| key.eq_ignore_ascii_case(&host_key))
                && {
                    let os = device.os.to_ascii_lowercase();
                    os.contains("win") || os.contains("mac") || os.contains("darwin")
                }
        });
        ensure!(allowed, "saved device identity is unavailable");
        let request = match (change, options) {
            (true, Some(options)) => UnlockVaultRequest::Save {
                secret: password,
                options,
            },
            (true, None) => UnlockVaultRequest::Forget,
            (false, _) => UnlockVaultRequest::Read,
        };
        access(owner.as_deref(), &host_key, request).map(|value| value.map(|credential| credential.options))
    })
    .await
    .map_err(|_| "credential store unavailable".to_owned())?
    .map_err(|error| error.to_string())
}

fn current_owner() -> Result<Option<String>> {
    if !crate::config::auth_required() {
        return Ok(None);
    }
    let session = crate::account::current_session().ok_or_else(|| anyhow::anyhow!("login required"))?;
    Ok(Some(session.user_id))
}

// Pin the account to the console that established the authenticated session.
pub fn for_console() -> Option<UnlockVault> {
    let owner = current_owner().ok()?;
    Some(std::sync::Arc::new(move |host_key, request| {
        ensure!(current_owner()? == owner, "account changed");
        let value = access(owner.as_deref(), host_key, request)?;
        ensure!(current_owner()? == owner, "account changed");
        Ok(value)
    }))
}

fn access(owner: Option<&str>, host_key: &str, request: UnlockVaultRequest) -> Result<Option<UnlockCredential>> {
    ensure!(airhand_link::secure::unhex32(host_key).is_some(), "invalid authenticated host key");
    let owner = owner.unwrap_or("local");
    let key = format!(
        "Yunshu/RemoteUnlock/{:x}/{host_key}",
        Sha256::digest(owner.as_bytes())
    );
    match request {
        UnlockVaultRequest::Read => platform(&key, Operation::Read)?.map(decode).transpose(),
        UnlockVaultRequest::Forget => {
            platform(&key, Operation::Forget)?;
            Ok(None)
        }
        UnlockVaultRequest::Save { secret, options } => {
            let secret = match secret {
                Some(secret) => secret,
                None => {
                    decode(
                        platform(&key, Operation::Read)?
                            .ok_or_else(|| anyhow::anyhow!("missing credential"))?,
                    )?
                    .secret
                }
            };
            ensure!(
                !secret.0.is_empty()
                    && secret.0.len() <= 512
                    && !secret.0.chars().any(char::is_control),
                "invalid credential"
            );
            ensure!(
                matches!(
                    options.method,
                    UnlockMethod::Auto | UnlockMethod::Pin | UnlockMethod::Password
                ),
                "invalid unlock method"
            );
            let credential = UnlockCredential { secret, options };
            platform(&key, Operation::Save(encode(&credential)?))?;
            Ok(Some(credential))
        }
    }
}

fn encode(credential: &UnlockCredential) -> Result<UnlockSecret> {
    let mut stored = UnlockSecret(serde_json::to_string(&(
        credential.options,
        credential.secret.0.as_str(),
    ))?);
    // Old credentials were stored as raw strings, which cannot contain a NUL.
    stored.0.insert(0, '\0');
    Ok(stored)
}

fn decode(mut stored: UnlockSecret) -> Result<UnlockCredential> {
    if let Some(data) = stored.0.strip_prefix('\0') {
        let (options, secret) = serde_json::from_str::<(UnlockOptions, UnlockSecret)>(data)?;
        return Ok(UnlockCredential { secret, options });
    }
    Ok(UnlockCredential {
        secret: std::mem::take(&mut stored),
        options: UnlockOptions {
            method: UnlockMethod::Auto,
            auto_unlock: true,
            submit: true,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_credential_uses_automatic_method_and_submission() {
        let value = decode(UnlockSecret("123456".into())).unwrap();
        assert!(value.secret.0 == "123456");
        assert_eq!(value.options.method, UnlockMethod::Auto);
        assert!(value.options.auto_unlock);
        assert!(value.options.submit);
    }

    #[test]
    fn stored_credential_preserves_method_and_toggles() {
        let value = UnlockCredential {
            secret: UnlockSecret("123456".into()),
            options: UnlockOptions {
                method: UnlockMethod::Pin,
                auto_unlock: false,
                submit: false,
            },
        };
        let stored = decode(encode(&value).unwrap()).unwrap();
        assert!(stored.secret == value.secret);
        assert_eq!(stored.options.method, UnlockMethod::Pin);
        assert!(!stored.options.auto_unlock);
        assert!(!stored.options.submit);
    }
}

enum Operation {
    Read,
    Save(UnlockSecret),
    Forget,
}

#[cfg(windows)]
fn platform(key: &str, request: Operation) -> Result<Option<UnlockSecret>> {
    use windows::Win32::Foundation::ERROR_NOT_FOUND;
    use windows::Win32::Security::Credentials::*;
    use windows::core::{HRESULT, PCWSTR, PWSTR};
    let mut name: Vec<u16> = key.encode_utf16().chain(Some(0)).collect();
    let missing = HRESULT::from_win32(ERROR_NOT_FOUND.0);
    match request {
        Operation::Read => unsafe {
            let mut entry = std::ptr::null_mut();
            match CredReadW(PCWSTR(name.as_ptr()), CRED_TYPE_GENERIC, None, &mut entry) {
                Err(error) if error.code() == missing => return Ok(None),
                other => other?,
            }
            let credential = &*entry;
            let result =
                if credential.CredentialBlob.is_null() || credential.CredentialBlobSize == 0 {
                    None
                } else {
                    let bytes = std::slice::from_raw_parts(
                        credential.CredentialBlob,
                        credential.CredentialBlobSize as usize,
                    );
                    std::str::from_utf8(bytes)
                        .ok()
                        .map(|text| UnlockSecret(text.to_owned()))
                };
            CredFree(entry.cast());
            Ok(result)
        },
        Operation::Save(mut secret) => {
            let entry = CREDENTIALW {
                Type: CRED_TYPE_GENERIC,
                TargetName: PWSTR(name.as_mut_ptr()),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                CredentialBlob: secret.0.as_mut_ptr(),
                CredentialBlobSize: secret.0.len() as u32,
                ..Default::default()
            };
            unsafe { CredWriteW(&entry, 0)? };
            Ok(None)
        }
        Operation::Forget => {
            match unsafe { CredDeleteW(PCWSTR(name.as_ptr()), CRED_TYPE_GENERIC, None) } {
                Err(error) if error.code() == missing => {}
                other => other?,
            }
            Ok(None)
        }
    }
}

#[cfg(target_os = "ios")]
fn platform(key: &str, request: Operation) -> Result<Option<UnlockSecret>> {
    use security_framework::passwords::{
        PasswordOptions, delete_generic_password_options, generic_password, set_generic_password_options,
    };
    const ITEM_NOT_FOUND: i32 = -25300;
    let mut options = PasswordOptions::new_generic_password("app.airhand.client.remote-unlock", key);
    options.use_protected_keychain();
    options.set_access_synchronized(Some(false));
    match request {
        Operation::Read => match generic_password(options) {
            Ok(bytes) => Ok(Some(UnlockSecret(String::from_utf8(bytes)?))),
            Err(error) if error.code() == ITEM_NOT_FOUND => Ok(None),
            Err(error) => Err(error.into()),
        },
        Operation::Save(secret) => {
            set_generic_password_options(secret.0.as_bytes(), options)?;
            Ok(None)
        }
        Operation::Forget => match delete_generic_password_options(options) {
            Ok(_) => Ok(None),
            Err(error) if error.code() == ITEM_NOT_FOUND => Ok(None),
            Err(error) => Err(error.into()),
        },
    }
}

#[cfg(target_os = "macos")]
fn platform(key: &str, request: Operation) -> Result<Option<UnlockSecret>> {
    use security_framework::passwords::{
        delete_generic_password, get_generic_password, set_generic_password,
    };
    const SERVICE: &str = "app.airhand.client.remote-unlock";
    const ITEM_NOT_FOUND: i32 = -25300;
    match request {
        Operation::Read => match get_generic_password(SERVICE, key) {
            Ok(bytes) => Ok(Some(UnlockSecret(String::from_utf8(bytes)?))),
            Err(error) if error.code() == ITEM_NOT_FOUND => Ok(None),
            Err(error) => Err(error.into()),
        },
        Operation::Save(secret) => {
            set_generic_password(SERVICE, key, secret.0.as_bytes())?;
            Ok(None)
        }
        Operation::Forget => match delete_generic_password(SERVICE, key) {
            Ok(_) => Ok(None),
            Err(error) if error.code() == ITEM_NOT_FOUND => Ok(None),
            Err(error) => Err(error.into()),
        },
    }
}

#[cfg(target_os = "linux")]
fn platform(key: &str, request: Operation) -> Result<Option<UnlockSecret>> {
    const SERVICE: &str = "app.airhand.client.remote-unlock";
    let entry = keyring::Entry::new(SERVICE, key)?;
    match request {
        Operation::Read => match entry.get_password() {
            Ok(value) => Ok(Some(UnlockSecret(value))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(error.into()),
        },
        Operation::Save(secret) => {
            entry.set_password(&secret.0)?;
            Ok(None)
        }
        Operation::Forget => match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(error.into()),
        },
    }
}
