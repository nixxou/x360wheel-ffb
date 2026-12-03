//! Journal des événements, affiché dans l'onglet Journal (et alimenté par le crate `log`).

use std::collections::VecDeque;
use std::sync::Mutex;

const MAX_LINES: usize = 2000;

static LINES: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

pub fn push(msg: impl Into<String>) {
    let now = chrono_like_now();
    let line = format!("{now}  {}", msg.into());
    append_to_file(&line);
    let mut lines = LINES.lock().unwrap();
    lines.push_back(line);
    while lines.len() > MAX_LINES {
        lines.pop_front();
    }
}

/// Copie du journal dans %LOCALAPPDATA%\x360wheel-ffb\journal.log (rapports de bug, et
/// lecture possible quand l'application tourne en administrateur). Le fichier repart à zéro
/// au-delà de 1 Mo.
fn append_to_file(line: &str) {
    use std::io::Write;
    if cfg!(test) {
        return; // les tests n'écrivent pas dans le journal réel
    }
    let Some(dir) = dirs::data_local_dir().map(|d| d.join("x360wheel-ffb")) else { return };
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("journal.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 1_000_000) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{line}");
    }
}

pub fn snapshot() -> Vec<String> {
    LINES.lock().unwrap().iter().cloned().collect()
}

pub fn clear() {
    LINES.lock().unwrap().clear();
}

/// Heure locale hh:mm:ss sans dépendance supplémentaire.
fn chrono_like_now() -> String {
    #[repr(C)]
    struct SystemTime {
        year: u16,
        month: u16,
        dow: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        ms: u16,
    }
    unsafe extern "system" {
        fn GetLocalTime(st: *mut SystemTime);
    }
    let mut st = SystemTime { year: 0, month: 0, dow: 0, day: 0, hour: 0, minute: 0, second: 0, ms: 0 };
    // SAFETY: GetLocalTime remplit la structure SYSTEMTIME fournie.
    unsafe { GetLocalTime(&mut st) };
    format!("{:02}:{:02}:{:02}", st.hour, st.minute, st.second)
}

struct Logger;

impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Warn || m.target().starts_with("x360wheel")
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            push(format!("[{}] {}", r.level(), r.args()));
        }
    }
    fn flush(&self) {}
}

static LOGGER: Logger = Logger;

pub fn init() {
    let _ = log::set_logger(&LOGGER);
    log::set_max_level(log::LevelFilter::Info);
}
