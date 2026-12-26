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
pub fn dimensions(cols: u16, rows: u16) -> [u8; 4] {
    let [a, b] = cols.to_be_bytes();
    let [c, d] = rows.to_be_bytes();
    [a, b, c, d]
}
pub fn read_u32(reader: &mut impl Read) -> Result<usize> {
    let mut len = [0; 4];
    reader.read_exact(&mut len)?;
    Ok(u32::from_be_bytes(len) as usize)
}

pub const WORKSPACE: &[u8; 8] = b"NLSH0002";
pub const MAX_PANES: usize = 9;

// One transport per project. The envelope is length, opcode, pane id, payload.
// IDs are never reused during a host's lifetime. Only snapshots grant focus.
pub fn frame(op: u8, pane: u32, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(9 + data.len());
    out.extend_from_slice(&((5 + data.len()) as u32).to_be_bytes());
    out.push(op);
    out.extend_from_slice(&pane.to_be_bytes());
    out.extend_from_slice(data);
    out
}
pub fn read_frame(r: &mut impl Read, max: usize) -> Result<(u8, u32, Vec<u8>)> {
    let len = read_u32(r)?;
    anyhow::ensure!((5..=max + 5).contains(&len), "帧长度无效");
    let mut op = [0];
    r.read_exact(&mut op)?;
    let pane = read_u32(r)? as u32;
    let mut data = vec![0; len - 5];
    r.read_exact(&mut data)?;
    Ok((op[0], pane, data))
}
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct Panel {
    pub id: u32,
    pub agent: String,
    pub state: String,
}
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub serial: u64,
    pub git: bool,
    pub path: String,
}
#[derive(serde::Serialize, serde::Deserialize, Debug, Default)]
pub struct Listing {
    pub query: Query,
    pub root: String,
    pub rows: Vec<(String, bool)>,
    pub error: String,
}
