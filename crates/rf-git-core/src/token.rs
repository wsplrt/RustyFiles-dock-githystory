//! Хранение OAuth-токена GitHub.
//!
//! В Windows токен лежит только в Credential Manager (Generic credential, цель
//! [`CREDENTIAL_TARGET`]) — не в файле конфига и не в реестре. Вне Windows
//! [`default_token_store`] возвращает память: это путь только для разработки
//! и тестов, токен в таком хранилище не переживает перезапуск.

use std::sync::Arc;

use parking_lot::RwLock;

use crate::{Error, Result};

/// Цель generic credential в Credential Manager.
pub const CREDENTIAL_TARGET: &str = "rf-git-dock/github-oauth-token";

/// Имя пользователя credential-записи (видно в «Диспетчере учётных данных»).
pub const CREDENTIAL_USER: &str = "rf-git-dock";

/// Хранилище токена. Реализации обязаны не писать токен в лог и не в файл.
pub trait TokenStore: Send + Sync {
    /// Сохранённый токен или `Ok(None)`, если входа не было.
    fn load(&self) -> Result<Option<String>>;
    /// Сохранить (или заменить) токен.
    fn save(&self, token: &str) -> Result<()>;
    /// Удалить токен (logout). Идемпотентно.
    fn delete(&self) -> Result<()>;
}

/// Хранилище в оперативной памяти: тесты и не-Windows разработка.
#[derive(Default)]
pub struct MemoryTokenStore {
    value: RwLock<Option<String>>,
}

impl MemoryTokenStore {
    /// Пустое хранилище.
    pub fn new() -> Self {
        MemoryTokenStore::default()
    }
}

impl TokenStore for MemoryTokenStore {
    fn load(&self) -> Result<Option<String>> {
        Ok(self.value.read().clone())
    }

    fn save(&self, token: &str) -> Result<()> {
        *self.value.write() = Some(token.to_string());
        Ok(())
    }

    fn delete(&self) -> Result<()> {
        *self.value.write() = None;
        Ok(())
    }
}

/// Хранилище в Windows Credential Manager через CredWriteW/CredReadW/CredDeleteW.
#[cfg(windows)]
pub struct WindowsTokenStore;

#[cfg(windows)]
impl WindowsTokenStore {
    /// Создаёт хранилище (Credential Manager сам создаётся при первой записи).
    pub fn new() -> Self {
        WindowsTokenStore
    }
}

#[cfg(windows)]
impl Default for WindowsTokenStore {
    fn default() -> Self {
        WindowsTokenStore::new()
    }
}

/// Хранилище, которое всегда отказывает: вне Windows настоящего Credential Manager нет,
/// и молча падать в память было бы нечестно по отношению к безопасности.
#[cfg(not(windows))]
pub struct UnsupportedTokenStore;

#[cfg(not(windows))]
impl TokenStore for UnsupportedTokenStore {
    fn load(&self) -> Result<Option<String>> {
        Err(Error::UnsupportedPlatform("Windows Credential Manager доступен только в Windows".into()))
    }

    fn save(&self, _token: &str) -> Result<()> {
        Err(Error::UnsupportedPlatform("Windows Credential Manager доступен только в Windows".into()))
    }

    fn delete(&self) -> Result<()> {
        Err(Error::UnsupportedPlatform("Windows Credential Manager доступен только в Windows".into()))
    }
}

/// Реализация по умолчанию для платформы: Credential Manager в Windows,
/// память — в остальных окружениях (разработка и тесты).
pub fn default_token_store() -> Arc<dyn TokenStore> {
    #[cfg(windows)]
    {
        Arc::new(WindowsTokenStore::new())
    }
    #[cfg(not(windows))]
    {
        Arc::new(MemoryTokenStore::new())
    }
}

/// Маскирует токен для отображения в логе/подписи («gho_…a1b2»): полный токен никуда не печатаем.
pub fn mask_token(token: &str) -> String {
    if token.len() <= 8 {
        return "•••".into();
    }
    let tail: String = token.chars().rev().take(4).collect::<String>().chars().rev().collect();
    format!("{}…{tail}", &token[..4.min(token.len())])
}

#[cfg(windows)]
mod windows_impl {
    use super::*;
    use windows::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW,
    };
    use windows::core::{PCWSTR, PWSTR};

    /// HRESULT от ERROR_NOT_FOUND (1168): записи ещё нет — это не ошибка для load/delete.
    const HRESULT_NOT_FOUND: i32 = 0x8007_04BAu32 as i32;

    fn is_not_found(error: &windows::core::Error) -> bool {
        error.code().0 == HRESULT_NOT_FOUND
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    impl TokenStore for WindowsTokenStore {
        fn load(&self) -> Result<Option<String>> {
            let target = wide(CREDENTIAL_TARGET);
            let mut credential: *mut CREDENTIALW = std::ptr::null_mut();
            match unsafe { CredReadW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, Some(0), &mut credential) } {
                Ok(()) => {}
                Err(e) if is_not_found(&e) => return Ok(None),
                Err(e) => return Err(Error::CredentialStore(format!("CredReadW: {e}"))),
            }
            if credential.is_null() {
                return Ok(None);
            }
            // Копируем blob до CredFree: после освобождения указатель недействителен.
            let (size, blob) = unsafe {
                (
                    (*credential).CredentialBlobSize as usize,
                    (*credential).CredentialBlob,
                )
            };
            let bytes: Vec<u8> = if size == 0 || blob.is_null() {
                Vec::new()
            } else {
                unsafe { std::slice::from_raw_parts(blob, size) }.to_vec()
            };
            unsafe { CredFree(credential as *const std::ffi::c_void) };
            if bytes.is_empty() {
                return Ok(None);
            }
            Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
        }

        fn save(&self, token: &str) -> Result<()> {
            let target = wide(CREDENTIAL_TARGET);
            let user = wide(CREDENTIAL_USER);
            let mut blob = token.as_bytes().to_vec();
            let mut credential: CREDENTIALW = unsafe { std::mem::zeroed() };
            credential.Type = CRED_TYPE_GENERIC;
            credential.TargetName = PWSTR(target.as_ptr().cast_mut());
            credential.UserName = PWSTR(user.as_ptr().cast_mut());
            credential.CredentialBlobSize = blob.len() as u32;
            credential.CredentialBlob = blob.as_mut_ptr();
            credential.Persist = CRED_PERSIST_LOCAL_MACHINE;
            unsafe { CredWriteW(&credential, Some(0)) }
                .map_err(|e| Error::CredentialStore(format!("CredWriteW: {e}")))?;
            // blob/target/user живут до конца вызова — CredWriteW копирует их синхронно.
            let _ = &mut blob;
            Ok(())
        }

        fn delete(&self) -> Result<()> {
            let target = wide(CREDENTIAL_TARGET);
            match unsafe { CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, Some(0)) } {
                Ok(()) => Ok(()),
                Err(e) if is_not_found(&e) => Ok(()),
                Err(e) => Err(Error::CredentialStore(format!("CredDeleteW: {e}"))),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_round_trip() {
        let store = MemoryTokenStore::new();
        assert_eq!(store.load().unwrap(), None);
        store.save("gho_example").unwrap();
        assert_eq!(store.load().unwrap().as_deref(), Some("gho_example"));
        store.delete().unwrap();
        store.delete().unwrap(); // идемпотентно
        assert_eq!(store.load().unwrap(), None);
    }

    #[test]
    fn mask_never_shows_the_middle() {
        let masked = mask_token("gho_secretsecret42");
        assert!(!masked.contains("secretsecret"));
        assert!(masked.contains("42"));
    }
}
