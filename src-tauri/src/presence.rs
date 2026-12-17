// Присутствие клиента. Пока приложение открыто, служба проверяет диски с полным
// темпом (интервалы из настроек). Без клиента — приложение закрыто — служба
// переходит в экономный режим: те же проверки, но реже, чтобы не нагружать систему.
//
// Сигнал присутствия — heartbeat клиента по пайпу (каждые 10 с, пока процесс
// клиента жив) и любой API-запрос (в т.ч. из веб-интерфейса).
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

static LAST_SEEN_MS: AtomicI64 = AtomicI64::new(0); // 0 — клиента ещё не видели
static STARTED_MS: AtomicI64 = AtomicI64::new(0);
static BACKGROUND: AtomicBool = AtomicBool::new(true);
static POLL_SEC: AtomicI64 = AtomicI64::new(15); // pollStateSec — период опроса веб-клиента

/// После старта службы клиент считается «ещё живым» минимум столько времени:
/// у приложения есть время передать heartbeat / первый запрос.
const MIN_LIFE_MS: i64 = 5 * 60_000;

/// Вызывается при старте службы/ядра.
pub fn started() {
    let now = crate::db::now_ms();
    STARTED_MS.store(now, Ordering::SeqCst);
    LAST_SEEN_MS.store(0, Ordering::SeqCst);
}

/// Отметить: клиент только что был на связи.
pub fn touch() {
    LAST_SEEN_MS.store(crate::db::now_ms(), Ordering::SeqCst);
}

pub fn set_poll_sec(sec: i64) {
    POLL_SEC.store(sec.clamp(5, 120), Ordering::SeqCst);
}

/// Собирать ли данные при закрытом приложении (фоновый режим службы).
pub fn set_background(on: bool) {
    BACKGROUND.store(on, Ordering::SeqCst);
}

pub fn background_enabled() -> bool {
    BACKGROUND.load(Ordering::SeqCst)
}

fn since_seen(now: i64) -> i64 {
    let last = LAST_SEEN_MS.load(Ordering::SeqCst);
    if last <= 0 {
        i64::MAX
    } else {
        (now - last).max(0)
    }
}

fn poll_ms() -> i64 {
    POLL_SEC.load(Ordering::SeqCst) * 1000
}

/// Приложение открыто (или веб-клиент активен): был на связи за последние
/// 3 периода опроса, но не меньше 45 с.
pub fn client_online() -> bool {
    let now = crate::db::now_ms();
    since_seen(now) < 45_000.max(poll_ms() * 3)
}

/// Клиента нет уже давно (4 периода опроса, но не меньше 5 минут) и служба
/// работает дольше MIN_LIFE_MS.
pub fn client_gone() -> bool {
    let now = crate::db::now_ms();
    now - STARTED_MS.load(Ordering::SeqCst) >= MIN_LIFE_MS && since_seen(now) > (5 * 60_000).max(poll_ms() * 4)
}

/// Службе с выключенным фоновым режимом нужно завершиться: клиента нет,
/// данные собирать некому.
pub fn should_exit() -> bool {
    !background_enabled() && client_gone()
}

#[cfg(test)]
mod tests {
    use super::*;

    // статика общая — вся последовательность в одном тесте
    #[test]
    fn client_presence_follows_heartbeat() {
        set_poll_sec(15);
        set_background(true);
        started();
        assert!(!client_online(), "до первого запроса клиента нет");
        assert!(!client_gone(), "сразу после старта служба считает клиента живым");
        assert!(!should_exit());

        touch();
        assert!(client_online());
        LAST_SEEN_MS.store(crate::db::now_ms() - 30_000, Ordering::SeqCst);
        assert!(client_online(), "30 с без heartbeat — ещё онлайн (окно 45 с)");
        LAST_SEEN_MS.store(crate::db::now_ms() - 60_000, Ordering::SeqCst);
        assert!(!client_online(), "60 с без heartbeat — экономный режим");

        LAST_SEEN_MS.store(crate::db::now_ms() - 6 * 60_000, Ordering::SeqCst);
        STARTED_MS.store(crate::db::now_ms() - MIN_LIFE_MS - 1, Ordering::SeqCst);
        assert!(client_gone(), "клиент давно пропал");
        assert!(!should_exit(), "фоновый режим включён — служба работает");
        set_background(false);
        assert!(should_exit(), "фоновый режим выключен и клиента нет — службе пора выходить");
        set_background(true);
        STARTED_MS.store(crate::db::now_ms(), Ordering::SeqCst);
        assert!(!should_exit(), "молодой службе дают время на подключение клиента");
    }
}
