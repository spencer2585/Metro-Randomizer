//! Door hold for Gen 3 (FireRed / LeafGreen, Emerald): the game waits at a door
//! until the app says where it goes.
//!
//! Every warp ends the same way: `WarpIntoMap()` (reads the destination), then
//! the main callback becomes `CB2_LoadMap`. Every pointer to `CB2_LoadMap` is
//! replaced by one to a small routine (`hook`):
//! - Not armed: it just runs `CB2_LoadMap`.
//! - Armed (the app wrote 1 to `gate`, it's going through a door into another
//!   game): it sets `gate+1` (waiting) and returns, every frame, on the faded screen,
//!   until the app sets `gate+2` (go). Then it applies the destination again (the
//!   app has rewritten sWarpDestination): location = sWarpDestination,
//!   `LoadCurrentMapData()` (keeping the last map section, for the name popup),
//!   `SetPlayerCoordsFromWarp()`, and carries on with `CB2_LoadMap`.
//!
//! The functions are found in the ROM being built (so any revision works), by the
//! shape of `WarpIntoMap`: push {lr}; bl ApplyCurrentWarp; bl LoadCurrentMapData;
//! bl SetPlayerCoordsFromWarp; pop {r0}; bx r0, where ApplyCurrentWarp starts by
//! loading gLastUsedWarp, gSaveBlock1Ptr and sWarpDestination.
//!
//! The routine goes in the ROM's unused end, after a header the play session looks
//! for: "ERHOLD", version, pad, the gate's address (u32).

/// Where the hook goes (ROM offset; the last 256 bytes, unused in AP's ROMs).
pub const AT: usize = 0x00FF_FF00;
pub const MAGIC: &[u8; 6] = b"ERHOLD";
pub const VERSION: u8 = 1;
/// The gate (armed, waiting, go; +4: scratch): the last bytes of EWRAM, unused by
/// both games.
pub const GATE: u32 = 0x0203_FFF8;

#[derive(Debug)]
pub struct Found {
    pub warp_into_map: u32,
    pub load_current_map_data: u32,
    pub set_player_coords: u32,
    pub save_block1_ptr: u32,
    pub warp_destination: u32,
    /// sLastMapSectionId (Emerald; FireRed's LoadCurrentMapData doesn't set one).
    pub last_map_section: Option<u32>,
    pub cb2_load_map: u32,
}

fn u16_at(rom: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes(rom.get(off..off + 2)?.try_into().ok()?))
}
fn u32_at(rom: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(rom.get(off..off + 4)?.try_into().ok()?))
}

/// A Thumb BL at ROM offset `off`: its target (ROM address).
fn bl_target(rom: &[u8], off: usize) -> Option<u32> {
    let (hi, lo) = (u16_at(rom, off)?, u16_at(rom, off + 2)?);
    if hi & 0xF800 != 0xF000 || lo & 0xF800 != 0xF800 {
        return None;
    }
    let mut d = (((hi & 0x7FF) as i32) << 12) | (((lo & 0x7FF) as i32) << 1);
    if d & 0x40_0000 != 0 {
        d -= 0x80_0000;
    }
    Some((0x0800_0000 + off as i64 + 4 + d as i64) as u32)
}

/// `ldr rX, [pc, #imm]` at ROM offset `off`: the value loaded.
fn pc_literal(rom: &[u8], off: usize) -> Option<u32> {
    let op = u16_at(rom, off)?;
    if op & 0xF800 != 0x4800 {
        return None;
    }
    let at = ((off + 4) & !3) + (op & 0xFF) as usize * 4;
    u32_at(rom, at)
}

fn off_of(addr: u32) -> usize {
    (addr & 0x01FF_FFFF) as usize
}

pub fn find(rom: &[u8]) -> Result<Found, String> {
    let mut hits = Vec::new();
    let end = rom.len().min(AT);
    let mut i = 0;
    while i + 18 <= end {
        // push {lr} ... pop {r0}; bx r0
        if u16_at(rom, i) == Some(0xB500) && u16_at(rom, i + 14) == Some(0xBC01) && u16_at(rom, i + 16) == Some(0x4700) {
            if let (Some(a), Some(b), Some(c)) = (bl_target(rom, i + 2), bl_target(rom, i + 6), bl_target(rom, i + 10)) {
                let ao = off_of(a);
                // ApplyCurrentWarp: ldr r3,=gLastUsedWarp; ldr r0,=gSaveBlock1Ptr; ldr r2,[r0]
                let lits = (pc_literal(rom, ao), pc_literal(rom, ao + 2));
                if let (Some(last), Some(sb1)) = lits {
                    if u16_at(rom, ao + 4) == Some(0x6802) && last >> 24 == 0x02 && sb1 >> 24 == 0x03 {
                        // ... then ldr r0,=sWarpDestination after copying the location.
                        let wd = (6..24).step_by(2).find_map(|k| pc_literal(rom, ao + k).filter(|v| v >> 24 == 0x02 && *v != last));
                        if let Some(wd) = wd {
                            hits.push((0x0800_0000 + i as u32, b, c, sb1, wd));
                        }
                    }
                }
            }
        }
        i += 2;
    }
    let [(wim, b, c, sb1, wd)] = hits[..] else {
        return Err(format!("door hold: found {} WarpIntoMap candidates, need 1", hits.len()));
    };
    // ldr r1,=sLastMapSectionId; ldr r4,=gMapHeader; ldrb r0,[r4,#0x14]; strh r0,[r1]
    let bo = off_of(b);
    let last_map_section = (u16_at(rom, bo + 2).is_some_and(|op| op & 0xFF00 == 0x4900)
        && u16_at(rom, bo + 6) == Some(0x7D20)
        && u16_at(rom, bo + 8) == Some(0x8008))
    .then(|| pc_literal(rom, bo + 2))
    .flatten();
    // CB2_LoadMap: what callers set as the main callback right after WarpIntoMap.
    let mut counts: std::collections::HashMap<u32, usize> = Default::default();
    let mut i = 0;
    while i + 8 <= end {
        if bl_target(rom, i) == Some(wim) {
            if let Some(v) = pc_literal(rom, i + 4) {
                if v & 1 == 1 && v >> 24 == 0x08 {
                    *counts.entry(v).or_default() += 1;
                }
            }
        }
        i += 2;
    }
    let cb2 = counts.into_iter().max_by_key(|(_, n)| *n).map(|(v, _)| v).ok_or("door hold: no CB2_LoadMap")?;
    Ok(Found {
        warp_into_map: wim,
        load_current_map_data: b,
        set_player_coords: c,
        save_block1_ptr: sb1,
        warp_destination: wd,
        last_map_section,
        cb2_load_map: cb2 & !1,
    })
}

/// The routine, assembled for ROM address `base` (4-aligned).
fn assemble(base: u32, f: &Found) -> Vec<u8> {
    let mut code: Vec<u16> = Vec::new();
    // Literal pool order (after the code, 4-aligned).
    const LIT: [&str; 7] = ["gate", "wd", "sb1", "sec", "load", "coords", "cb2"];
    let lit_vals = [GATE, f.warp_destination, f.save_block1_ptr, f.last_map_section.unwrap_or(GATE + 4), f.load_current_map_data | 1, f.set_player_coords | 1, f.cb2_load_map | 1];
    // Code is 0x4C bytes; the pool starts right after.
    const POOL: u32 = 0x4C;
    let ldr = |rd: u16, at: u32, lit: &str| -> u16 {
        let idx = LIT.iter().position(|l| *l == lit).unwrap() as u32;
        let target = POOL + idx * 4;
        let pc = (at + 4) & !3;
        0x4800 | (rd << 8) | ((target - pc) / 4) as u16
    };
    let branch = |cond: u16, at: u32, to: u32| -> u16 { cond | ((((to as i32 - (at as i32 + 4)) / 2) as u16) & 0xFF) };
    let bl = |at: u32, to: u32| -> [u16; 2] {
        let d = to as i32 - (at as i32 + 4);
        [0xF000 | (((d >> 12) & 0x7FF) as u16), 0xF800 | (((d >> 1) & 0x7FF) as u16)]
    };
    const RELEASE: u32 = 0x16;
    const ORIG: u32 = 0x3E;
    const DONE: u32 = 0x44;
    const VIA_R3: u32 = 0x4A;
    code.push(0xB530); // 00 push {r4, r5, lr}
    code.push(ldr(4, 0x02, "gate")); // 02 ldr r4, =gate
    code.push(0x7820); // 04 ldrb r0, [r4]        armed?
    code.push(0x2800); // 06 cmp r0, #0
    code.push(branch(0xD000, 0x08, ORIG)); // 08 beq orig
    code.push(0x78A0); // 0A ldrb r0, [r4, #2]    go?
    code.push(0x2800); // 0C cmp r0, #0
    code.push(branch(0xD100, 0x0E, RELEASE)); // 0E bne release
    code.push(0x2001); // 10 movs r0, #1
    code.push(0x7060); // 12 strb r0, [r4, #1]    waiting
    code.push(0xE000 | ((((DONE as i32 - (0x14 + 4)) / 2) as u16) & 0x7FF)); // 14 b done
    code.push(0x2000); // 16 release: movs r0, #0
    code.push(0x7020); // 18 strb r0, [r4]
    code.push(0x7060); // 1A strb r0, [r4, #1]
    code.push(0x70A0); // 1C strb r0, [r4, #2]
    code.push(ldr(0, 0x1E, "wd")); // 1E ldr r0, =sWarpDestination
    code.push(ldr(1, 0x20, "sb1")); // 20 ldr r1, =gSaveBlock1Ptr
    code.push(0x6809); // 22 ldr r1, [r1]
    code.push(0x6802); // 24 ldr r2, [r0]
    code.push(0x604A); // 26 str r2, [r1, #4]     location = sWarpDestination
    code.push(0x6842); // 28 ldr r2, [r0, #4]
    code.push(0x608A); // 2A str r2, [r1, #8]
    code.push(ldr(4, 0x2C, "sec")); // 2C ldr r4, =sLastMapSectionId
    code.push(0x8825); // 2E ldrh r5, [r4]
    code.push(ldr(3, 0x30, "load")); // 30 ldr r3, =LoadCurrentMapData
    code.extend(bl(base + 0x32, base + VIA_R3)); // 32 bl via_r3
    code.push(0x8025); // 36 strh r5, [r4]
    code.push(ldr(3, 0x38, "coords")); // 38 ldr r3, =SetPlayerCoordsFromWarp
    code.extend(bl(base + 0x3A, base + VIA_R3)); // 3A bl via_r3
    code.push(ldr(3, ORIG, "cb2")); // 3E orig: ldr r3, =CB2_LoadMap
    code.extend(bl(base + 0x40, base + VIA_R3)); // 40 bl via_r3
    code.push(0xBC30); // 44 done: pop {r4, r5}
    code.push(0xBC01); // 46 pop {r0}
    code.push(0x4700); // 48 bx r0
    code.push(0x4718); // 4A via_r3: bx r3
    assert_eq!(code.len() * 2, POOL as usize);
    let mut out: Vec<u8> = code.iter().flat_map(|h| h.to_le_bytes()).collect();
    for v in lit_vals {
        out.extend(v.to_le_bytes());
    }
    out
}

/// Install the hold into a built ROM (16 MiB). Returns what was found.
pub fn install(rom: &mut Vec<u8>) -> Result<Found, String> {
    let f = find(rom)?;
    if rom.len() < AT + 0x100 {
        rom.resize(AT + 0x100, 0xFF);
    }
    if rom[AT..AT + 0x100].iter().any(|&b| b != 0xFF) {
        return Err("door hold: the end of the ROM isn't free".into());
    }
    let code_at = AT + 0x10;
    let hook = 0x0800_0000 + code_at as u32;
    // Every CB2_LoadMap pointer (they're all in literal pools, 4-aligned) -> the hook.
    let old = (f.cb2_load_map | 1).to_le_bytes();
    let mut n = 0;
    for i in (0..AT).step_by(4) {
        if rom[i..i + 4] == old {
            rom[i..i + 4].copy_from_slice(&(hook | 1).to_le_bytes());
            n += 1;
        }
    }
    if n == 0 {
        return Err("door hold: nothing points at CB2_LoadMap".into());
    }
    let mut head = MAGIC.to_vec();
    head.extend([VERSION, 0]);
    head.extend(GATE.to_le_bytes());
    rom[AT..AT + head.len()].copy_from_slice(&head);
    let code = assemble(hook, &f);
    rom[code_at..code_at + code.len()].copy_from_slice(&code);
    Ok(f)
}

/// The gate's address, if the ROM has the hold.
pub fn gate(rom: &[u8]) -> Option<u32> {
    let h = rom.get(AT..AT + 12)?;
    (h[..6] == MAGIC[..] && h[6] == VERSION).then(|| u32::from_le_bytes(h[8..12].try_into().unwrap()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assembles_to_the_expected_branches() {
        let f = Found {
            warp_into_map: 0x0808_556C,
            load_current_map_data: 0x0808_5460,
            set_player_coords: 0x0808_54F0,
            save_block1_ptr: 0x0300_5D8C,
            warp_destination: 0x0203_2568,
            last_map_section: Some(0x0203_2580),
            cb2_load_map: 0x0808_6964,
        };
        let code = assemble(0x08FF_FF10, &f);
        assert_eq!(code.len(), 0x4C + 7 * 4);
        let h = |o: usize| u16::from_le_bytes([code[o], code[o + 1]]);
        assert_eq!(h(0x08), 0xD019); // beq 0x3E
        assert_eq!(h(0x0E), 0xD102); // bne 0x16
        assert_eq!(h(0x14), 0xE016); // b 0x44
        // ldr r4,=gate at 0x02: pc 0x04 (aligned), pool 0x4C -> imm (0x4C-0x04)/4 = 0x12
        assert_eq!(h(0x02), 0x4C12);
        assert_eq!(u32::from_le_bytes(code[0x4C..0x50].try_into().unwrap()), GATE);
    }
}
