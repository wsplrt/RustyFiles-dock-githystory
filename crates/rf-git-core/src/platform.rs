//! Платформенные мелочи, которые нужны фоновому потоку (без GPUI):
//! открыть URL в браузере по умолчанию. В UI клики по ссылкам идут через
//! `cx.open_url`, а воркер (OAuth Device Flow) открывает страницу с кодом сам.

use crate::Result;

/// Открывает URL в браузере по умолчанию и возвращает управление сразу.
pub fn open_url(url: &str) -> Result<()> {
    #[cfg(windows)]
    {
        open_url_windows(url)
    }
    #[cfg(target_os = "macos")]
    {
        open_url_command("open", url)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        open_url_command("xdg-open", url)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = url;
        Err(crate::Error::UnsupportedPlatform("открытие браузера не реализовано на этой платформе".into()))
    }
}

#[cfg(windows)]
fn open_url_windows(url: &str) -> Result<()> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, w};

    let file = HSTRING::from(url.to_string());
    let params = HSTRING::new();
    let result = unsafe { ShellExecuteW(None, w!("open"), &file, &params, None, SW_SHOWNORMAL) };
    // ShellExecuteW возвращает HINSTANCE; значения <= 32 — код ошибки.
    if result.0 as isize <= 32 {
        return Err(crate::Error::Http(format!(
            "браузер не открылся (ShellExecute код {})",
            result.0 as isize
        )));
    }
    Ok(())
}

#[cfg(all(unix, not(windows)))]
fn open_url_command(program: &str, url: &str) -> Result<()> {
    use std::process::{Command, Stdio};

    Command::new(program)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| crate::Error::Http(format!("не удалось запустить {program}: {e}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn open_url_is_available_on_this_platform() {
        // На целевой платформе (Windows) и в dev-окружении (Linux/macOS) функция есть;
        // реальный браузер в unit-тестах не дёргаем.
        let _ = super::open_url;
    }
}
