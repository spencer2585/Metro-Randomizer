//! The two building blocks AP uses for ROM patches: bsdiff4 base patches and
//! "token" lists (byte-level edits at offsets). Formats match AP's worlds/Files.py.

/// Apply a bsdiff4 (BSDIFF40, bzip2) patch, as made by Python's `bsdiff4` module.
pub fn apply_bsdiff4(source: &[u8], patch: &[u8]) -> Result<Vec<u8>, String> {
    let patcher = qbsdiff::Bspatch::new(patch).map_err(|e| format!("bad base patch: {e}"))?;
    let mut out = Vec::with_capacity(patcher.hint_target_size() as usize);
    patcher.apply(source, std::io::Cursor::new(&mut out)).map_err(|e| format!("base patch failed: {e}"))?;
    Ok(out)
}

// APTokenTypes
const WRITE: u8 = 0;
const COPY: u8 = 1;
const RLE: u8 = 2;
const AND_8: u8 = 3;
const OR_8: u8 = 4;
const XOR_8: u8 = 5;

pub struct Token {
    pub kind: u8,
    pub offset: u32,
    pub data: Vec<u8>,
}

/// Parse AP's token binary: u32 count, then (u8 type, u32 offset, u32 size, data).
pub fn parse_tokens(blob: &[u8]) -> Result<Vec<Token>, String> {
    let rd = |p: usize| -> Result<u32, String> {
        blob.get(p..p + 4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .ok_or_else(|| "truncated token data".to_string())
    };
    let count = rd(0)?;
    let mut pos = 4;
    let mut out = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let kind = *blob.get(pos).ok_or("truncated token data")?;
        let offset = rd(pos + 1)?;
        let size = rd(pos + 5)? as usize;
        let data = blob.get(pos + 9..pos + 9 + size).ok_or("truncated token data")?.to_vec();
        out.push(Token { kind, offset, data });
        pos += 9 + size;
    }
    Ok(out)
}

/// Apply tokens in order, exactly like AP's apply_tokens.
pub fn apply_tokens(rom: &mut Vec<u8>, tokens: &[Token]) -> Result<(), String> {
    for t in tokens {
        let off = t.offset as usize;
        let need = |n: usize, rom: &mut Vec<u8>| {
            if rom.len() < off + n {
                rom.resize(off + n, 0);
            }
        };
        match t.kind {
            AND_8 | OR_8 | XOR_8 => {
                need(1, rom);
                let arg = t.data[0];
                rom[off] = match t.kind {
                    AND_8 => rom[off] & arg,
                    OR_8 => rom[off] | arg,
                    _ => rom[off] ^ arg,
                };
            }
            COPY | RLE => {
                let len = u32::from_le_bytes(t.data[..4].try_into().unwrap()) as usize;
                let mut v = [0u8; 8];
                let rest = &t.data[4..];
                v[..rest.len().min(8)].copy_from_slice(&rest[..rest.len().min(8)]);
                let value = u64::from_le_bytes(v) as usize;
                need(len, rom);
                if t.kind == COPY {
                    let src: Vec<u8> = rom[value..value + len].to_vec();
                    rom[off..off + len].copy_from_slice(&src);
                } else {
                    rom[off..off + len].fill(value as u8);
                }
            }
            WRITE => {
                need(t.data.len(), rom);
                rom[off..off + t.data.len()].copy_from_slice(&t.data);
            }
            other => return Err(format!("unknown token type {other}")),
        }
    }
    Ok(())
}
