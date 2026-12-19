//! One user-initiated handoff, scoped to a private directory and one dialect.
use super::{Engine, Plan, parse};
use std::{io::Write, os::unix::net::UnixStream, path::PathBuf, time::Duration};
use tokio::{io::AsyncReadExt, net::UnixListener};

const UNAVAILABLE: &str = "Could not connect. Start a new MCP review in SQL Assistant.";
struct Inbox(PathBuf);
impl Drop for Inbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0.join("plan"));
        let _ = std::fs::remove_dir(&self.0);
    }
}

pub fn code() -> Result<String, &'static str> {
    let mut key = [0u8; 16];
    rustls::crypto::ring::default_provider()
        .secure_random
        .fill(&mut key)
        .map_err(|_| UNAVAILABLE)?;
    Ok(format!("{:032x}", u128::from_be_bytes(key)))
}
fn directory(code: &str) -> Result<PathBuf, &'static str> {
    if code.len() != 32 || !code.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(UNAVAILABLE);
    }
    Ok(std::env::temp_dir().join(format!("ds-{code}")))
}
pub async fn receive(code: String, engine: Engine) -> Result<Plan, &'static str> {
    let path = directory(&code)?;
    crate::desktop::storage::private_dir(&path).map_err(|_| UNAVAILABLE)?;
    let inbox = Inbox(path);
    let listener = UnixListener::bind(inbox.0.join("plan")).map_err(|_| UNAVAILABLE)?;
    tokio::time::timeout(Duration::from_secs(120), async {
        let (socket, _) = listener.accept().await.map_err(|_| UNAVAILABLE)?;
        let mut payload = String::new();
        socket
            .take(16500)
            .read_to_string(&mut payload)
            .await
            .map_err(|_| UNAVAILABLE)?;
        let (dialect, ticket) = payload.split_once('\n').ok_or(UNAVAILABLE)?;
        if dialect != engine.name() {
            return Err("MCP dialect differs from this connection.");
        }
        parse(engine, ticket)
    })
    .await
    .map_err(|_| "MCP review expired. Start a new session.")?
}

pub(super) fn send(code: &str, engine: Engine, ticket: &str) -> Result<String, &'static str> {
    let mut socket = UnixStream::connect(directory(code)?.join("plan")).map_err(|_| UNAVAILABLE)?;
    socket
        .set_write_timeout(Some(Duration::from_secs(2)))
        .map_err(|_| UNAVAILABLE)?;
    write!(socket, "{}\n{ticket}", engine.name()).map_err(|_| UNAVAILABLE)?;
    Ok("Sent a draft for desktop review. The user must verify it in DataStudio.".into())
}
