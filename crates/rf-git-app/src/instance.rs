//! Один экземпляр приложения и команды между копиями.
//!
//! Как дополнение Rusty Files наша программа может запуститься второй раз
//! (кнопка «Открыть» в настройках, ярлык из автозагрузки): второй запуск не плодит
//! вторую кнопку, а просит первую показать/скрыть поповер (именованное событие toggle).
//! Перед удалением дополнения Rusty Files зовёт `<id>.exe --uninstall` и ждёт до двух минут:
//! [`uninstall_cleanup`] просит работающую копию завершиться, ждёт освобождения mutex,
//! удаляет токен GitHub из Credential Manager и значение автозапуска из реестра (если было).
//! Настройки в `%APPDATA%\rf-git-dock` не трогаем — как у hyperdrive остаётся его конфиг.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Вторая копия попросила первую открыть/закрыть поповер.
pub static PENDING_TOGGLE: AtomicBool = AtomicBool::new(false);
/// `--uninstall` попросил завершить работу.
pub static EXIT_REQUESTED: AtomicBool = AtomicBool::new(false);

/// Забрать флаг toggle (поставил слушатель событий).
pub fn take_pending_toggle() -> bool {
    PENDING_TOGGLE.swap(false, Ordering::SeqCst)
}

/// Просили ли завершиться (работающая копия смотрит это в поллинге кнопки).
pub fn exit_requested() -> bool {
    EXIT_REQUESTED.load(Ordering::SeqCst)
}

#[cfg(windows)]
mod win {
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{CloseHandle, GetLastError, HANDLE};
    use windows::Win32::System::Registry::{
        HKEY_CURRENT_USER, KEY_SET_VALUE, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
    };
    use windows::Win32::System::Threading::{
        CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, ResetEvent, SetEvent, WaitForMultipleObjects,
    };
    use windows_core::w;

    use super::EXIT_REQUESTED;
    use super::PENDING_TOGGLE;

    pub const MUTEX_NAME: windows_core::PCWSTR = w!("Local\\rf-git-dock.instance");
    pub const TOGGLE_EVENT: windows_core::PCWSTR = w!("Local\\rf-git-dock.toggle");
    pub const EXIT_EVENT: windows_core::PCWSTR = w!("Local\\rf-git-dock.exit");
    /// ERROR_ALREADY_EXISTS: mutex уже держит первая копия.
    const ERROR_ALREADY_EXISTS: u32 = 183;

    /// Держит копию единственной: пока жив этот страж, вторая копия уходит в toggle.
    pub struct InstanceGuard {
        handle: HANDLE,
    }

    impl Drop for InstanceGuard {
        fn drop(&mut self) {
            if !self.handle.is_invalid() {
                let _ = unsafe { CloseHandle(self.handle) };
            }
        }
    }

    /// `Ok(Some(_))` — мы первая копия; `Ok(None)` — первая уже работает.
    pub fn acquire() -> Result<Option<InstanceGuard>, String> {
        let handle = unsafe { CreateMutexW(None, false, MUTEX_NAME) }.map_err(|e| e.to_string())?;
        if unsafe { GetLastError() }.0 == ERROR_ALREADY_EXISTS {
            let _ = unsafe { CloseHandle(handle) };
            return Ok(None);
        }
        Ok(Some(InstanceGuard { handle }))
    }

    fn signal(name: windows_core::PCWSTR) {
        if let Ok(event) = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, name) } {
            let _ = unsafe { SetEvent(event) };
            let _ = unsafe { CloseHandle(event) };
        }
    }

    /// Попросить первую копию показать/скрыть поповер.
    pub fn signal_toggle() {
        signal(TOGGLE_EVENT);
    }

    /// Попросить первую копию завершиться.
    pub fn signal_exit() {
        signal(EXIT_EVENT);
    }

    /// Слушатель toggle/exit: живёт на своём потоке до сигнала exit.
    pub fn start_listeners() {
        std::thread::Builder::new()
            .name("rf-git-instance".into())
            .spawn(move || unsafe {
                let Ok(toggle) = CreateEventW(None, true, false, TOGGLE_EVENT) else { return };
                let Ok(exit) = CreateEventW(None, true, false, EXIT_EVENT) else {
                    let _ = CloseHandle(toggle);
                    return;
                };
                let handles = [toggle, exit];
                loop {
                    let r = WaitForMultipleObjects(&handles, false, INFINITE);
                    match r.0 {
                        0 => {
                            PENDING_TOGGLE.store(true, std::sync::atomic::Ordering::SeqCst);
                            let _ = ResetEvent(toggle);
                        }
                        1 => {
                            EXIT_REQUESTED.store(true, std::sync::atomic::Ordering::SeqCst);
                            break;
                        }
                        _ => break,
                    }
                }
                let _ = CloseHandle(toggle);
                let _ = CloseHandle(exit);
            })
            .ok();
    }

    /// Подождать, пока mutex освободится (или создать-закрыть свежий, если копии нет).
    pub fn wait_until_free(timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            match unsafe { CreateMutexW(None, false, MUTEX_NAME) } {
                Ok(handle) => {
                    let busy = unsafe { GetLastError() }.0 == ERROR_ALREADY_EXISTS;
                    let _ = unsafe { CloseHandle(handle) };
                    if !busy {
                        return true;
                    }
                }
                Err(_) => {
                    if Instant::now() >= deadline {
                        return false;
                    }
                }
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Убрать значение автозапуска из HKCU\...\Run (приложение его само не создаёт;
    /// чистим на случай ручной/будущей установки — правило «undo» из docs/addons.md).
    fn remove_autostart_value() {
        let subkey = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
        let mut key = windows::Win32::System::Registry::HKEY::default();
        if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey, None, KEY_SET_VALUE, &mut key) }.is_err() {
            return;
        }
        let _ = unsafe { RegDeleteValueW(key, w!("rf-git-dock")) };
        let _ = unsafe { RegCloseKey(key) };
    }

    /// `--uninstall`: завершить работающую копию, убрать токен и автозапуск.
    pub fn uninstall_cleanup() {
        signal_exit();
        if wait_until_free(Duration::from_secs(8)) {
            log::info!("rf-git-dock: работающая копия завершена перед --uninstall");
        } else {
            log::warn!("rf-git-dock: работающая копия не завершилась вовремя; продолжаем очистку");
        }
        // Токен живёт вне папки программы (Credential Manager) — удаляем его вместе с дополнением.
        // Настройки в %APPDATA%\rf-git-dock остаются (как конфиг у hyperdrive после Remove).
        match rf_git_core::default_token_store().delete() {
            Ok(()) => log::info!("rf-git-dock: --uninstall удалил сохранённый токен GitHub"),
            Err(e) => log::warn!("rf-git-dock: --uninstall не смог удалить токен: {e}"),
        }
        remove_autostart_value();
    }
}

/// Первая копия приложения. На не-Windows платформы всегда «первая».
#[cfg(windows)]
pub use win::{InstanceGuard, acquire, signal_toggle, start_listeners, uninstall_cleanup};

#[cfg(not(windows))]
pub struct InstanceGuard;

#[cfg(not(windows))]
pub fn acquire() -> Result<Option<InstanceGuard>, String> {
    Ok(Some(InstanceGuard))
}

#[cfg(not(windows))]
pub fn signal_toggle() {}

#[cfg(not(windows))]
pub fn start_listeners() {}

#[cfg(not(windows))]
pub fn uninstall_cleanup() {
    use rf_git_core::TokenStore as _;
    let _ = rf_git_core::default_token_store().delete();
}
