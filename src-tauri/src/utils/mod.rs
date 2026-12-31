//! Small helpers shared across the shell.

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn sha256_of(path: &std::path::Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(&hasher.finalize()))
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
/// Windows), so the OS never hands them to a `bind(:0)` or an outgoing connection. They are
/// [`STRIDE`] apart, because the sidecar moves up from a taken preferred port and must not land
/// on another test's port. Test processes start at scattered places, since sidecar tests run
/// child test processes whose PIDs are close to the parent's.
#[cfg(test)]
pub fn free_port() -> u16 {
    use std::sync::atomic::{AtomicU32, Ordering};
    const FIRST: u32 = 20_000;
    const STRIDE: u32 = 16;
    const SLOTS: u32 = (32_000 - FIRST) / STRIDE;
    static NEXT: std::sync::OnceLock<AtomicU32> = std::sync::OnceLock::new();
    let next =
        NEXT.get_or_init(|| AtomicU32::new(std::process::id().wrapping_mul(2_654_435_761) % SLOTS));
    for _ in 0..SLOTS {
        let slot = next.fetch_add(1, Ordering::Relaxed) % SLOTS;
        let port = (FIRST + slot * STRIDE) as u16;
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
    panic!("no free loopback port from {FIRST} on");
}
