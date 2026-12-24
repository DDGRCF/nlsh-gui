use anyhow::Result;
use std::io::Read;

pub const MAGIC: &[u8; 8] = b"NLSH0001";
pub fn valid_name(s: &str) -> bool {
    (1..=48).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}
pub fn packet(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 4);
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(data);
    out
}
pub fn size(cols: u16, rows: u16) -> Vec<u8> {
    let mut out = vec![0; 4];
    out.extend_from_slice(&cols.to_be_bytes());
    out.extend_from_slice(&rows.to_be_bytes());
    out
}
pub fn read_u32(reader: &mut impl Read) -> Result<usize> {
    let mut len = [0; 4];
    reader.read_exact(&mut len)?;
    Ok(u32::from_be_bytes(len) as usize)
}
