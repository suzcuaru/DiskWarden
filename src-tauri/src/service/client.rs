// Клиент пайпа службы DiskWardenService: транспорт "запрос → байты ответа".
#![allow(dead_code)]

pub const PIPE_NAME: &str = r"\\.\pipe\diskwarden-smart";

#[cfg(windows)]
pub fn query_via_service_raw() -> Option<Vec<u8>> {
    pipe_roundtrip("*")
}

#[cfg(windows)]
fn pipe_roundtrip(request: &str) -> Option<Vec<u8>> {
    use std::io::{Read, Write};
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(PIPE_NAME)
        .ok()?;
    let mut req = request.as_bytes().to_vec();
    req.push(b'\n');
    f.write_all(&req).ok()?;
    let mut lenb = [0u8; 4];
    f.read_exact(&mut lenb).ok()?;
    let len = u32::from_le_bytes(lenb) as usize;
    if len == 0 || len > 8 * 1024 * 1024 {
        return None;
    }
    let mut out = vec![0u8; len];
    f.read_exact(&mut out).ok()?;
    Some(out)
}
