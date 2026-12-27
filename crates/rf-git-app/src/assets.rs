//! Встроенные SVG-иконки (AssetSource для GPUI).
//!
//! Рисуем сами, без внешних файлов: `git-branch` для кнопки-компаньона —
//! три точки и соединительная ветка, как в lucide `git-branch`.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

const GIT_BRANCH_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="6" cy="5" r="2.5"/><circle cx="6" cy="19" r="2.5"/><circle cx="18" cy="5" r="2.5"/><path d="M6 7.5v9"/><path d="M18 7.5V10a4 4 0 0 1-4 4H8.5"/></svg>"##;

/// Ассеты приложения: карта «путь → встроенные байты».
pub struct EmbeddedAssets;

impl AssetSource for EmbeddedAssets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(match path {
            "icons/git-branch.svg" => Some(Cow::Borrowed(GIT_BRANCH_SVG.as_bytes())),
            _ => None,
        })
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(if path.is_empty() || path == "icons" {
            vec![SharedString::from("icons/git-branch.svg")]
        } else {
            Vec::new()
        })
    }
}
