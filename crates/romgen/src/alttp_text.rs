//! ALttP text encoding: a port of AP's `CompressedTextMapper.convert` (Text.py),
//! used for messages that mention another game ("Hookshot for FireRed!") and so
//! can't be precomputed. The character tables come from the preset (exported
//! from AP), and the preset carries test strings with AP's encodings, which the
//! tests below check against.
//!
//! The quirks of AP's word wrapping are kept on purpose so output is identical.

use serde::Deserialize;
use std::collections::HashMap;

/// A character is either one glyph (written as 0x00, glyph) or a raw byte sequence.
#[derive(Deserialize, Clone)]
#[serde(untagged)]
enum Glyph {
    One(u8),
    Raw(Vec<u8>),
}

#[derive(Deserialize)]
pub struct TextEncoder {
    char_map: HashMap<String, Glyph>,
    kanji: HashMap<String, u8>,
    alpha_offset: u8,
    number_offset: u8,
    special_commands: HashMap<String, Vec<u8>>,
    #[serde(default)]
    pub tests: HashMap<String, String>,
}

const WRAP: usize = 14;

impl TextEncoder {
    fn charlen(c: char) -> usize {
        match c {
            '>' | '¼' | '½' | '♥' => 2,
            '@' => 4,
            'ᚋ' | 'ᚌ' | 'ᚍ' | 'ᚎ' => 2,
            _ => 1,
        }
    }

    fn wordlen(word: &str) -> usize {
        word.chars().map(Self::charlen).sum()
    }

    /// Split so the first part's width is at most `length`.
    fn splitword(word: &str, length: usize) -> (String, String) {
        let mut l = 0;
        let mut split = 0;
        for (i, c) in word.char_indices() {
            if l + Self::charlen(c) > length {
                split = i;
                return (word[..split].to_string(), word[split..].to_string());
            }
            l += Self::charlen(c);
            split = i + c.len_utf8();
        }
        (word[..split].to_string(), word[split..].to_string())
    }

    /// RawMBTextMapper.convert: two bytes per character.
    fn raw(&self, text: &str, out: &mut Vec<u8>) {
        for c in text.to_lowercase().chars() {
            let s = c.to_string();
            if let Some(&k) = self.kanji.get(&s) {
                out.extend([0x01, k]);
                continue;
            }
            let g = if c.is_ascii_digit() {
                Glyph::One((c as u8).wrapping_add(self.number_offset))
            } else if c.is_ascii_lowercase() {
                Glyph::One((c as u8).wrapping_add(self.alpha_offset))
            } else {
                self.char_map.get(&s).or_else(|| self.char_map.get(" ")).cloned().unwrap_or(Glyph::One(0xFF))
            };
            match g {
                Glyph::One(v) => out.extend([0x00, v]),
                Glyph::Raw(v) => out.extend(v),
            }
        }
    }

    /// MultiByteCoreTextMapper.convert (pause = true, wrap = 14).
    fn multibyte(&self, text: &str) -> Result<Vec<u8>, String> {
        let text = text.to_uppercase();
        let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
        lines.reverse(); // pop from the end = pop(0)
        let mut out = Vec::new();
        let mut lineindex = 0usize;
        let is_intro = text.contains("{INTRO}");
        let mut first_line = true;

        while let Some(line) = lines.pop() {
            let mut linespace = WRAP as isize; // goes negative in AP too
            if line.starts_with('{') {
                if line == "{PAGEBREAK}" {
                    if lineindex % 3 != 0 {
                        out.push(0x7E);
                    }
                    lineindex = 0;
                }
                let cmd = self.special_commands.get(&line).ok_or_else(|| format!("unknown text command {line}"))?;
                out.extend(cmd);
                continue;
            }
            let mut words: Vec<String> = line.split(' ').map(str::to_string).collect();
            words.reverse();
            if first_line {
                first_line = false;
            } else {
                out.push(match lineindex {
                    0 => 0x74,
                    1 => 0x75,
                    _ => 0x76,
                });
            }
            let mut pending_space = false;
            while let Some(word) = words.pop() {
                if Self::wordlen(&word) > WRAP {
                    let (first, rest) = Self::splitword(&word, linespace.max(0) as usize);
                    words.push(rest);
                    let rest_line: Vec<&str> = words.iter().rev().map(String::as_str).collect();
                    lines.push(rest_line.join(" "));
                    self.raw(&first, &mut out);
                    break;
                }
                let wl = Self::wordlen(&word) as isize;
                if wl <= linespace {
                    if pending_space {
                        self.raw(" ", &mut out);
                    }
                    if wl < linespace {
                        pending_space = true;
                    }
                    // AP: linespace -= (wordlen + 1) if pending_space else 0
                    if pending_space {
                        linespace -= wl + 1;
                    }
                    self.raw(&word, &mut out);
                } else {
                    words.push(word);
                    let rest_line: Vec<&str> = words.iter().rev().map(String::as_str).collect();
                    lines.push(rest_line.join(" "));
                    break;
                }
            }
            if is_intro && lineindex < 3 {
                out.extend(std::iter::repeat(0xFF).take(linespace.max(0) as usize));
            }
            let has_more = lines.len() > 1 || lines.last().is_some_and(|l| !l.starts_with('{'));
            lineindex += 1;
            if lineindex % 3 == 0 && has_more {
                out.push(0x7E);
            }
            if lineindex >= 3 && has_more && lines.last().map(String::as_str) != Some("{PAGEBREAK}") {
                out.push(0x73);
            }
        }
        Ok(out)
    }

    /// CompressedTextMapper.convert: what goes into the ROM's text block.
    pub fn encode(&self, text: &str) -> Result<Vec<u8>, String> {
        let inbuf = self.multibyte(text)?;
        let bufsize = inbuf.len() + 7 * inbuf.iter().filter(|&&b| b == 0x6A).count() + 2;
        if bufsize > 0x800 {
            return Err("text too long".into());
        }
        let mut out = vec![0xFB];
        let mut it = inbuf.into_iter();
        let next = |it: &mut std::vec::IntoIter<u8>| it.next().ok_or_else(|| "truncated text".to_string());
        while let Some(val) = it.next() {
            match val {
                0xFF => out.push(val),
                0x00 => out.push(next(&mut it)?),
                0x01 => {
                    out.push(0xFD);
                    out.push(next(&mut it)?);
                }
                v if v >= 0x67 => {
                    match v {
                        0x73 => out.push(0xF6),
                        0x74 => out.push(0xF7),
                        0x75 => out.push(0xF8),
                        0x76 => out.push(0xF9),
                        0x7E => out.push(0xFA),
                        0x7A => out.push(0xFC),
                        _ => out.extend([0xFE, v]),
                    }
                    if matches!(v, 0x6B | 0x6C | 0x6D | 0x6E | 0x77 | 0x78 | 0x79 | 0x7A) {
                        out.push(next(&mut it)?);
                    }
                }
                _ => return Err("unexpected byte in text".into()),
            }
        }
        Ok(out)
    }
}

/// hud_format_text: a player name for the HUD's "for X" / "from X" line.
pub fn hud_name(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for c in text.to_lowercase().chars() {
        match c {
            'a'..='z' => out.extend([0x5D + (c as u8 - b'a'), 0x29]),
            '0'..='8' => out.extend([0x77 + (c as u8 - b'0'), 0x29]),
            '9' => out.extend([0x4B, 0x29]),
            ' ' | '_' => out.extend([0x7F, 0x00]),
            _ => out.extend([0x2A, 0x29]),
        }
    }
    while out.len() < 32 {
        out.extend([0x7F, 0x00]);
    }
    out.truncate(32);
    out
}
