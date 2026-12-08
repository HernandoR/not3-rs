//! Small helpers shared across the shell.

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer).expect("the OS random source is available");
    hex(&buffer)
}

/// `value` as one POSIX shell word.
pub fn sh_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// The current time as RFC 3339 with milliseconds, in UTC.
pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// A free loopback port that no other test in this process is given.
///
/// The ports lie below the ephemeral range (32768 and up on Linux, 49152 and up on macOS and
/// Windows), so the OS never hands them to a `bind(:0)` or an outgoing connection. A test can
/// release its port and bind it again without another test taking it in between.
#[cfg(test)]
pub fn free_port() -> u16 {
    use std::sync::atomic::{AtomicU32, Ordering};
    const FIRST: u32 = 20_000;
    const END: u32 = 32_000;
    // Test processes running side by side start at different ports.
    static NEXT: std::sync::OnceLock<AtomicU32> = std::sync::OnceLock::new();
    let next = NEXT.get_or_init(|| AtomicU32::new(std::process::id() % 1_000 * 12));
    for _ in FIRST..END {
        let port = (FIRST + next.fetch_add(1, Ordering::Relaxed) % (END - FIRST)) as u16;
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
    panic!("no free loopback port between {FIRST} and {END}");
}
