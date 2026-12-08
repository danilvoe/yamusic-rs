//! Проверка новой сборки на aurorarepos.ru при запуске.
//!
//! Аврора не обновляет приложения из репозитория автоматически, поэтому при
//! старте один раз спрашиваем каталог и, если там лежит более новая пара
//! `ver`+`release`, показываем тост и пометку в профиле. Сеть и разбор идут в
//! фоновом потоке; недоступный каталог, ошибка HTTP или неожиданный ответ
//! никак не показываются пользователю.

use crate::config::log;
use crate::App;
use serde::Deserialize;
use slint::ComponentHandle;
use std::cmp::Ordering;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::time::Duration;

/// Каталог автора; в ответе — массив приложений с `ver` и `release`.
const URL: &str = "https://aurorarepos.ru/api/site/author/114";
/// Слаг приложения в каталоге: по нему находим свою строку, даже если у автора
/// появились другие приложения.
const SLUG: &str = "iandeks-muzyka-rs";

static CHECKED: AtomicBool = AtomicBool::new(false);

#[derive(Deserialize)]
struct ReleaseItem {
    #[serde(default)]
    slug: String,
    #[serde(default)]
    name: String,
    #[serde(default, deserialize_with = "as_text")]
    ver: String,
    #[serde(default, deserialize_with = "as_text")]
    release: String,
}

/// `release` каталог отдаёт строкой, но число тоже принимаем: формат ответа
/// не наш, ломаться из-за этого не должны.
fn as_text<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(match value {
        serde_json::Value::String(text) => text,
        serde_json::Value::Number(number) => number.to_string(),
        _ => String::new(),
    })
}

/// Проверить каталог один раз за запуск. Вызывается только с UI-потока после
/// создания окна; результат приходит через `invoke_from_event_loop`.
pub fn check(ui: &App) {
    if CHECKED.swap(true, AtomicOrdering::SeqCst) {
        return;
    }
    let weak = ui.as_weak();
    let spawned = std::thread::Builder::new().name("update-check".into()).spawn(move || {
        let Some((ver, release)) = fetch() else { return };
        let local_ver = env!("CARGO_PKG_VERSION");
        let local_release = env!("APP_BUILD");
        if !is_newer(&ver, &release, local_ver, local_release) {
            return;
        }
        let label = format!("{ver}-{release}");
        let text = format!("Доступна новая сборка {label}");
        log(format!("обновление: доступна сборка {label}, у нас {local_ver}-{local_release}"));
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            ui.set_update(label.into());
            crate::show_toast(&ui, &text);
        });
    });
    if let Err(err) = spawned {
        log(format!("обновление: не удалось запустить проверку: {err}"));
    }
}

/// Запросить каталог и выбрать свою строку. Любая сеть/разбор — `None`:
/// пользователь не должен узнать о неудачной проверке.
fn fetch() -> Option<(String, String)> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(8))
        .user_agent(concat!("yamusic-rs/", env!("CARGO_PKG_VERSION")))
        .build()
        .ok()?;
    let body = client
        .get(URL)
        .send()
        .ok()?
        .error_for_status()
        .ok()?
        .text()
        .ok()?;
    let items: Vec<ReleaseItem> = serde_json::from_str(&body).ok()?;
    let item = pick(items)?;
    if item.ver.trim().is_empty() || item.release.trim().is_empty() {
        return None;
    }
    Some((item.ver, item.release))
}

/// Своя строка: сначала по слагу, затем по имени, если слаг переименуют.
fn pick(items: Vec<ReleaseItem>) -> Option<ReleaseItem> {
    let mut by_name = None;
    for item in items {
        if item.slug == SLUG {
            return Some(item);
        }
        if by_name.is_none() && item.name.contains("Музыка RS") {
            by_name = Some(item);
        }
    }
    by_name
}

/// `true`, если удалённая пара новее локальной. Версия сравнивается по
/// числовым сегментам, `release` — только при равной версии.
fn is_newer(remote_ver: &str, remote_release: &str, local_ver: &str, local_release: &str) -> bool {
    // Пара неполная — сравнивать нечего: молчим, а не угадываем.
    let (Some(remote), Some(local)) = (parse_ver(remote_ver), parse_ver(local_ver)) else {
        return false;
    };
    let (Some(remote_release), Some(local_release)) =
        (parse_release(remote_release), parse_release(local_release))
    else {
        return false;
    };
    match compare_ver(&remote, &local) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => remote_release > local_release,
    }
}

fn parse_ver(text: &str) -> Option<Vec<u64>> {
    let core = text.trim().split(['-', '+']).next()?;
    let mut parts = Vec::new();
    for part in core.split('.') {
        let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            return None;
        }
        parts.push(digits.parse().ok()?);
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts)
    }
}

fn compare_ver(a: &[u64], b: &[u64]) -> Ordering {
    let len = a.len().max(b.len());
    for index in 0..len {
        let left = a.get(index).copied().unwrap_or(0);
        let right = b.get(index).copied().unwrap_or(0);
        match left.cmp(&right) {
            Ordering::Equal => {}
            other => return other,
        }
    }
    Ordering::Equal
}

fn parse_release(text: &str) -> Option<u64> {
    let digits: String = text.trim().chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::{compare_ver, is_newer, parse_release, parse_ver, pick, ReleaseItem};
    use std::cmp::Ordering;

    #[test]
    fn newer_version_wins_over_release() {
        // Каталог: 1.1.11-86, у нас 1.2.0-52 — обновления нет, хотя release больше.
        assert!(!is_newer("1.1.11", "86", "1.2.0", "52"));
        assert!(is_newer("1.2.1", "1", "1.2.0", "52"));
        assert!(is_newer("2.0", "0", "1.99.99", "999"));
    }

    #[test]
    fn release_breaks_version_tie() {
        assert!(is_newer("1.2.0", "53", "1.2.0", "52"));
        assert!(!is_newer("1.2.0", "52", "1.2.0", "52"));
        assert!(!is_newer("1.2.0", "51", "1.2.0", "52"));
    }

    #[test]
    fn malformed_values_never_report_update() {
        assert!(!is_newer("", "1", "1.2.0", "52"));
        assert!(!is_newer("beta", "1", "1.2.0", "52"));
        assert!(!is_newer("1.2.1", "", "1.2.0", "52"));
        assert!(!is_newer("1.2.1", "abc", "1.2.0", "52"));
    }

    #[test]
    fn version_segments_are_numeric_and_padded() {
        assert_eq!(compare_ver(&parse_ver("1.2").unwrap(), &parse_ver("1.2.0").unwrap()), Ordering::Equal);
        assert_eq!(compare_ver(&parse_ver("1.10").unwrap(), &parse_ver("1.9").unwrap()), Ordering::Greater);
        assert_eq!(parse_release("86 "), Some(86));
        assert_eq!(parse_release("86-1"), Some(86));
    }

    #[test]
    fn parses_catalog_payload() {
        let body = r#"[{"slug":"iandeks-muzyka-rs","name":"Яндекс Музыка RS","ver":"1.1.11","release":"86"}]"#;
        let items: Vec<ReleaseItem> = serde_json::from_str(body).unwrap();
        assert_eq!(items[0].ver, "1.1.11");
        assert_eq!(items[0].release, "86");
        // Каталог может прислать `release` числом — это не должно ломать разбор.
        let numeric = r#"[{"slug":"iandeks-muzyka-rs","ver":"1.1.11","release":86}]"#;
        let items: Vec<ReleaseItem> = serde_json::from_str(numeric).unwrap();
        assert_eq!(items[0].release, "86");
    }

    #[test]
    fn picks_own_application_by_slug() {
        let item = |slug: &str, name: &str| ReleaseItem {
            slug: slug.to_string(),
            name: name.to_string(),
            ver: "1.0".to_string(),
            release: "1".to_string(),
        };
        let items = vec![
            item("other", "Другое приложение"),
            item("iandeks-muzyka-rs", "Яндекс Музыка RS"),
        ];
        assert_eq!(pick(items).unwrap().slug, "iandeks-muzyka-rs");
        let renamed = vec![item("renamed", "Яндекс Музыка RS")];
        assert_eq!(pick(renamed).unwrap().slug, "renamed");
    }
}
