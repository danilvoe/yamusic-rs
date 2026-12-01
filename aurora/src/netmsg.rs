//! Понятные сообщения о сетевых сбоях.
//!
//! Общий `src/api.rs` отдаёт технические строки вида
//! `сеть: error sending request for url (...): ...`. Полный текст остаётся в
//! `log.txt`, а в интерфейсе пользователю достаточно сказать «нет сети».
//! Отказы доступа (`HTTP 401`/`HTTP 403`) не переписываются: по ним
//! `session` запускает продление токена, и текст нужен для распознавания.

/// Заменить техническую сетевую ошибку короткой причиной.
///
/// Префикс сообщения сохраняется: `«Трек» не загрузился: сеть: ...` станет
/// `«Трек» не загрузился: нет сети. Проверьте подключение.`
pub fn friendly(message: &str) -> String {
    let message = message.trim();
    if message.is_empty() || is_auth(message) {
        return message.to_string();
    }

    if let Some((before, _)) = message.split_once("сеть:") {
        let before = before.trim_end_matches([' ', ':', '—', '-']).trim();
        return if before.is_empty() {
            "Нет сети. Проверьте подключение.".to_string()
        } else {
            format!("{before}: нет сети. Проверьте подключение.")
        };
    }

    if message.contains("HTTP 5") {
        return "Сервер временно недоступен. Попробуйте позже.".to_string();
    }
    if message.contains("HTTP 429") {
        return "Слишком много запросов. Попробуйте позже.".to_string();
    }

    message.to_string()
}

/// Сетевая ошибка в сыром или уже переписанном виде. По этому признаку
/// `netretry` решает, стоит ли повторить загрузку автоматически.
pub fn is_network(message: &str) -> bool {
    let message = message.to_lowercase();
    message.contains("сеть:")
        || message.contains("нет сети")
        || message.contains("http 5")
        || message.contains("http 429")
        || message.contains("сервер временно недоступен")
        || message.contains("слишком много запросов")
}

/// Отказ доступа: такие сообщения не заменяем, иначе `session` не увидит 401.
fn is_auth(message: &str) -> bool {
    message.contains("HTTP 401")
        || message.contains("HTTP 403")
        || message.contains("токен не подошёл")
        || message.contains("не узнал токен")
}

#[cfg(test)]
mod tests {
    use super::friendly;

    #[test]
    fn hides_reqwest_chain_behind_short_reason() {
        assert_eq!(
            friendly("сеть: error sending request for url (https://api.music.yandex.net/): dns error"),
            "Нет сети. Проверьте подключение."
        );
        assert_eq!(
            friendly("Поиск не удался: сеть: connection timed out"),
            "Поиск не удался: нет сети. Проверьте подключение."
        );
        assert_eq!(
            friendly("«Трек» не загрузился: сеть: error decoding response body"),
            "«Трек» не загрузился: нет сети. Проверьте подключение."
        );
    }

    #[test]
    fn keeps_access_errors_for_session() {
        let message = "нет доступа (HTTP 401 Unauthorized) — токен не подошёл или истёк. Unauthorized";
        assert_eq!(friendly(message), message);
    }

    #[test]
    fn explains_server_errors() {
        assert_eq!(
            friendly("Хит-парад не загрузился: HTTP 503: Service Unavailable"),
            "Сервер временно недоступен. Попробуйте позже."
        );
        assert_eq!(
            friendly("HTTP 429: Too Many Requests"),
            "Слишком много запросов. Попробуйте позже."
        );
    }

    #[test]
    fn recognizes_network_and_access_errors() {
        assert!(super::is_network("сеть: connection reset"));
        assert!(super::is_network("Поиск не удался: нет сети. Проверьте подключение."));
        assert!(super::is_network("HTTP 503: Service Unavailable"));
        assert!(!super::is_network("нет доступа (HTTP 401) — токен не подошёл"));
        assert!(!super::is_network("Текст песни не найден"));
    }

    #[test]
    fn leaves_other_messages_alone() {
        assert_eq!(friendly("Текст песни не найден"), "Текст песни не найден");
        assert_eq!(friendly(""), "");
    }
}
