//! A small font reader and recogniser, written in Rust.
//!
//! It reads TrueType, OpenType, WOFF and WOFF2 files.  It takes the name table,
//! the metrics and the glyph widths, and builds a fingerprint.  The fingerprint
//! is compared with a reference set of fonts to say which family a file
//! belongs to.  The widths and metrics alone often identify a font when its
//! name table is removed.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use flate2::read::ZlibDecoder;
use serde::{Deserialize, Serialize};

/// Families used as the reference set.  All are open fonts on Google Fonts.
pub const REFERENCE: &[&str] = &[
    "Outfit",
    "Inter",
    "Roboto",
    "Open Sans",
    "Lato",
    "Montserrat",
    "Poppins",
    "Nunito Sans",
    "Raleway",
    "Work Sans",
    "Manrope",
    "DM Sans",
    "Space Grotesk",
    "Source Sans 3",
    "Mulish",
    "Rubik",
    "Karla",
    "Fira Sans",
    "Barlow",
    "Sora",
    "Urbanist",
    "Plus Jakarta Sans",
    "Archivo",
    "Figtree",
    "Hanken Grotesk",
    "Instrument Sans",
    "Arimo",
    "Titillium Web",
    "Jost",
    "Cabin",
];

/// Characters used for the fingerprint.  Lower-case letters show the most.
pub const SAMPLE: &str = "HamburgefontsivxWkaoegjmy0123456789";

const KNOWN_TAGS: [&str; 63] = [
    "cmap", "head", "hhea", "hmtx", "maxp", "name", "OS/2", "post", "cvt ", "fpgm", "glyf", "loca",
    "prep", "CFF ", "VORG", "EBDT", "EBLC", "gasp", "hdmx", "kern", "LTSH", "PCLT", "VDMX", "vhea",
    "vmtx", "BASE", "GDEF", "GPOS", "GSUB", "EBSC", "JSTF", "MATH", "CBDT", "CBLC", "COLR", "CPAL",
    "SVG ", "sbix", "acnt", "avar", "bdat", "bloc", "bsln", "cvar", "fdsc", "feat", "fmtx", "fvar",
    "gvar", "hsty", "just", "lcar", "mort", "morx", "opbd", "prop", "trak", "Zapf", "Silf", "Glat",
    "Gloc", "Feat", "Sill",
];

pub const MAX_FONT_BYTES: usize = 64 * 1024 * 1024;
const MAX_CMAP_CODES: usize = 100_000;

/// The font file cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontError(pub String);

impl std::fmt::Display for FontError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for FontError {}

fn be_u16(data: &[u8], at: usize) -> Option<u16> {
    let slice = data.get(at..at + 2)?;
    Some(u16::from_be_bytes([slice[0], slice[1]]))
}

fn be_i16(data: &[u8], at: usize) -> Option<i16> {
    let slice = data.get(at..at + 2)?;
    Some(i16::from_be_bytes([slice[0], slice[1]]))
}

fn be_u32(data: &[u8], at: usize) -> Option<u32> {
    let slice = data.get(at..at + 4)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn tag(data: &[u8], at: usize) -> Option<String> {
    let slice = data.get(at..at + 4)?;
    Some(String::from_utf8_lossy(slice).into_owned())
}

fn sfnt_tables(data: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, FontError> {
    if data.len() < 12 {
        return Err(FontError("file is too short".into()));
    }
    let count = be_u16(data, 4).unwrap_or(0) as usize;
    if count == 0 || count > 512 || 12 + count * 16 > data.len() {
        return Err(FontError("bad table count".into()));
    }
    let mut tables = BTreeMap::new();
    for index in 0..count {
        let at = 12 + index * 16;
        let Some(name) = tag(data, at) else {
            return Err(FontError("cut table directory".into()));
        };
        let offset = be_u32(data, at + 8).unwrap_or(0) as usize;
        let length = be_u32(data, at + 12).unwrap_or(0) as usize;
        if offset.saturating_add(length) > data.len() {
            return Err(FontError("table outside the file".into()));
        }
        tables.insert(name, data[offset..offset + length].to_vec());
    }
    Ok(tables)
}

fn inflate_zlib(data: &[u8], limit: usize) -> Result<Vec<u8>, FontError> {
    let mut out = Vec::new();
    ZlibDecoder::new(data)
        .take(limit as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| FontError("bad compression".into()))?;
    if out.len() > limit {
        return Err(FontError("the unpacked data is too large".into()));
    }
    Ok(out)
}

fn woff_tables(data: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, FontError> {
    if data.len() < 44 {
        return Err(FontError("short WOFF".into()));
    }
    let count = be_u16(data, 12).unwrap_or(0) as usize;
    if count == 0 || 44 + count * 20 > data.len() {
        return Err(FontError("bad WOFF directory".into()));
    }
    let mut tables = BTreeMap::new();
    let mut unpacked = 0usize;
    for index in 0..count {
        let at = 44 + index * 20;
        let name = tag(data, at).ok_or_else(|| FontError("cut WOFF directory".into()))?;
        let offset = be_u32(data, at + 4).unwrap_or(0) as usize;
        let comp_len = be_u32(data, at + 8).unwrap_or(0) as usize;
        let orig_len = be_u32(data, at + 12).unwrap_or(0) as usize;
        if offset > data.len()
            || comp_len > data.len() - offset
            || orig_len > MAX_FONT_BYTES
            || comp_len > MAX_FONT_BYTES
        {
            return Err(FontError("WOFF table outside the file".into()));
        }
        let blob = &data[offset..offset + comp_len];
        let table = if comp_len < orig_len {
            inflate_zlib(blob, orig_len)?
        } else {
            blob.to_vec()
        };
        if table.len() > orig_len {
            return Err(FontError(
                "a WOFF table is larger than its header says".into(),
            ));
        }
        unpacked = unpacked
            .checked_add(table.len())
            .ok_or_else(|| FontError("WOFF tables are too large".into()))?;
        if unpacked > MAX_FONT_BYTES {
            return Err(FontError("WOFF tables are too large".into()));
        }
        tables.insert(name, table);
    }
    Ok(tables)
}

fn base128(data: &[u8], pos: &mut usize) -> Result<u32, FontError> {
    let mut value: u32 = 0;
    for _ in 0..5 {
        let byte = *data
            .get(*pos)
            .ok_or_else(|| FontError("cut UIntBase128".into()))?;
        *pos += 1;
        if value & 0xFE00_0000 != 0 {
            return Err(FontError("bad UIntBase128".into()));
        }
        value = (value << 7) | (byte & 0x7F) as u32;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err(FontError("bad UIntBase128".into()))
}

fn woff2_tables(data: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, FontError> {
    if data.len() < 48 {
        return Err(FontError("short WOFF2".into()));
    }
    let count = be_u16(data, 12).unwrap_or(0) as usize;
    let compressed_size = be_u32(data, 20).unwrap_or(0) as usize;
    if count == 0 || count > 512 {
        return Err(FontError("bad WOFF2 table count".into()));
    }
    let mut pos = 48usize;
    struct Entry {
        tag: String,
        version: u8,
        orig_len: usize,
        trans_len: Option<usize>,
    }
    let mut entries: Vec<Entry> = Vec::with_capacity(count);
    for _ in 0..count {
        let flags = *data
            .get(pos)
            .ok_or_else(|| FontError("cut WOFF2 directory".into()))?;
        pos += 1;
        let index = (flags & 0x3F) as usize;
        let name = if index == 63 {
            let name = tag(data, pos).ok_or_else(|| FontError("cut WOFF2 tag".into()))?;
            pos += 4;
            name
        } else {
            KNOWN_TAGS
                .get(index)
                .ok_or_else(|| FontError("bad WOFF2 tag index".into()))?
                .to_string()
        };
        let version = flags >> 6;
        let orig_len = base128(data, &mut pos)? as usize;
        let transformed = ((name == "glyf" || name == "loca") && version == 0)
            || (name == "hmtx" && version == 1);
        let trans_len = if transformed {
            Some(base128(data, &mut pos)? as usize)
        } else {
            None
        };
        entries.push(Entry {
            tag: name,
            version,
            orig_len,
            trans_len,
        });
    }
    if pos + compressed_size > data.len() {
        return Err(FontError("cut WOFF2 data".into()));
    }
    let declared: usize = entries
        .iter()
        .map(|entry| entry.trans_len.unwrap_or(entry.orig_len))
        .sum();
    if declared > MAX_FONT_BYTES {
        return Err(FontError("WOFF2 tables are too large".into()));
    }
    // Stop at the total size the directory promised, not at the global limit.
    let mut stream = Vec::new();
    brotli::Decompressor::new(&data[pos..pos + compressed_size], 4096)
        .take(declared as u64 + 1)
        .read_to_end(&mut stream)
        .map_err(|_| FontError("bad WOFF2 compression".into()))?;
    if stream.len() > declared {
        return Err(FontError("WOFF2 data is larger than its tables".into()));
    }
    let mut tables = BTreeMap::new();
    let mut offset = 0usize;
    for entry in entries {
        let length = entry.trans_len.unwrap_or(entry.orig_len);
        if offset + length > stream.len() {
            return Err(FontError("WOFF2 table outside the stream".into()));
        }
        tables.insert(entry.tag.clone(), stream[offset..offset + length].to_vec());
        offset += length;
        // Keep the version beside the table so the hmtx reader knows when the
        // widths have the short transform.
        tables.insert(format!("{}@t", entry.tag), vec![b'0' + entry.version]);
    }
    Ok(tables)
}

fn name_records(blob: &[u8]) -> BTreeMap<u16, String> {
    let mut out = BTreeMap::new();
    if blob.len() < 6 {
        return out;
    }
    let count = be_u16(blob, 2).unwrap_or(0) as usize;
    let string_offset = be_u16(blob, 4).unwrap_or(0) as usize;
    for index in 0..count {
        let at = 6 + index * 12;
        let (Some(platform), Some(_encoding), Some(language), Some(name_id)) = (
            be_u16(blob, at),
            be_u16(blob, at + 2),
            be_u16(blob, at + 4),
            be_u16(blob, at + 6),
        ) else {
            break;
        };
        let Some(length) = be_u16(blob, at + 8).map(|v| v as usize) else {
            break;
        };
        let Some(offset) = be_u16(blob, at + 10).map(|v| v as usize) else {
            break;
        };
        let start = string_offset.saturating_add(offset);
        let end = start.saturating_add(length).min(blob.len());
        if start > blob.len() {
            continue;
        }
        let raw = &blob[start..end];
        let text = if platform == 3 || platform == 0 {
            char::decode_utf16(
                raw.chunks_exact(2)
                    .map(|chunk| u16::from_be_bytes([chunk[0], chunk[1]])),
            )
            .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect::<String>()
        } else if platform == 1 {
            raw.iter().map(|&byte| byte as char).collect()
        } else {
            String::from_utf8_lossy(raw).into_owned()
        };
        if !out.contains_key(&name_id) || language == 0x409 || language == 0 {
            out.insert(name_id, text);
        }
    }
    out
}

fn cmap_map(blob: &[u8]) -> BTreeMap<u32, u16> {
    let mut table = BTreeMap::new();
    if blob.len() < 4 {
        return table;
    }
    let count = be_u16(blob, 2).unwrap_or(0) as usize;
    let mut best: Option<(u8, &[u8])> = None;
    for index in 0..count {
        let at = 4 + index * 8;
        let (Some(platform), Some(encoding), Some(offset)) =
            (be_u16(blob, at), be_u16(blob, at + 2), be_u32(blob, at + 4))
        else {
            continue;
        };
        let offset = offset as usize;
        let rank = match (platform, encoding) {
            (3, 10) | (0, 4) | (0, 6) => 3,
            (3, 1) | (0, 3) => 2,
            _ => 0,
        };
        if rank > 0 && best.map(|(old, _)| rank > old).unwrap_or(true) && offset < blob.len() {
            best = Some((rank, &blob[offset..]));
        }
    }
    let Some((_, sub)) = best else {
        return table;
    };
    if sub.len() < 4 {
        return table;
    }
    let format = be_u16(sub, 0).unwrap_or(0);
    match format {
        4 => {
            if sub.len() < 16 {
                return table;
            }
            let seg_count = be_u16(sub, 6).unwrap_or(0) as usize / 2;
            if seg_count == 0 || sub.len() < 16 + seg_count * 8 {
                return table;
            }
            let ends_at = 14;
            let starts_at = 16 + seg_count * 2;
            let deltas_at = starts_at + seg_count * 2;
            let offsets_at = starts_at + seg_count * 4;
            for segment in 0..seg_count {
                let end = be_u16(sub, ends_at + segment * 2).unwrap_or(0) as u32;
                let start = be_u16(sub, starts_at + segment * 2).unwrap_or(0) as u32;
                if start > end || end == 0xFFFF {
                    continue;
                }
                let delta = be_i16(sub, deltas_at + segment * 2).unwrap_or(0) as i32;
                let range_offset = be_u16(sub, offsets_at + segment * 2).unwrap_or(0) as usize;
                for code in start..=end.min(0xFFFE) {
                    let glyph = if range_offset == 0 {
                        ((code as i32 + delta) & 0xFFFF) as u16
                    } else {
                        let at = offsets_at
                            + segment * 2
                            + range_offset
                            + (code as usize - start as usize) * 2;
                        let raw = be_u16(sub, at).unwrap_or(0);
                        if raw == 0 {
                            0
                        } else {
                            ((raw as i32 + delta) & 0xFFFF) as u16
                        }
                    };
                    if glyph != 0 {
                        table.insert(code, glyph);
                        if table.len() >= MAX_CMAP_CODES {
                            return table;
                        }
                    }
                }
            }
        }
        12 => {
            if sub.len() < 16 {
                return table;
            }
            let groups = be_u32(sub, 12).unwrap_or(0) as usize;
            let mut pos = 16;
            for _ in 0..groups.min(0x10000) {
                if pos + 12 > sub.len() {
                    break;
                }
                let start = be_u32(sub, pos).unwrap_or(0);
                let end = be_u32(sub, pos + 4).unwrap_or(0);
                let glyph = be_u32(sub, pos + 8).unwrap_or(0);
                pos += 12;
                if end < start || end - start > 0xFFFF {
                    continue;
                }
                for code in start..=end.min(0x10FFFF) {
                    table.insert(code, glyph.wrapping_add(code - start) as u16);
                    if table.len() >= MAX_CMAP_CODES {
                        return table;
                    }
                }
            }
        }
        6 => {
            if sub.len() < 10 {
                return table;
            }
            let first = be_u16(sub, 6).unwrap_or(0) as u32;
            let count = be_u16(sub, 8).unwrap_or(0) as usize;
            if sub.len() < 10 + count * 2 {
                return table;
            }
            for index in 0..count {
                let glyph = be_u16(sub, 10 + index * 2).unwrap_or(0);
                if glyph != 0 {
                    table.insert(first + index as u32, glyph);
                }
            }
        }
        0 => {
            for (code, &glyph) in sub.iter().enumerate().skip(6).take(256) {
                if glyph != 0 {
                    table.insert(code as u32, glyph as u16);
                }
            }
        }
        _ => {}
    }
    table
}

fn hmtx_widths(
    blob: &[u8],
    num_metrics: usize,
    num_glyphs: usize,
    tables: &BTreeMap<String, Vec<u8>>,
) -> Vec<u16> {
    if num_metrics == 0 || num_glyphs == 0 {
        return Vec::new();
    }
    let advanced = tables
        .get("hmtx@t")
        .map(|value| value.as_slice() == b"1")
        .unwrap_or(false);
    if advanced {
        if blob.len() < 1 + num_metrics * 2 {
            return Vec::new();
        }
        let _flags = blob[0];
        let mut widths: Vec<u16> = (0..num_metrics)
            .map(|index| be_u16(blob, 1 + index * 2).unwrap_or(0))
            .collect();
        if widths.is_empty() {
            return widths;
        }
        let last = *widths.last().unwrap_or(&0);
        widths.resize(num_glyphs, last);
        return widths;
    }
    let mut widths = Vec::with_capacity(num_glyphs);
    for index in 0..num_glyphs {
        let at = index.min(num_metrics - 1) * 4;
        let Some(width) = be_u16(blob, at) else {
            break;
        };
        widths.push(width);
    }
    widths
}

/// The parts of a font file that the recogniser needs.
#[derive(Clone, Debug)]
pub struct Font {
    pub tables: BTreeMap<String, Vec<u8>>,
    pub container: String,
    pub units_per_em: u16,
    pub mac_style: u16,
    pub ascender: i16,
    pub descender: i16,
    pub line_gap: i16,
    pub num_metrics: u16,
    pub num_glyphs: u16,
    pub os2_version: u16,
    pub weight_class: u16,
    pub width_class: u16,
    pub typo_ascender: i16,
    pub typo_descender: i16,
    pub typo_line_gap: i16,
    pub cap_height: i16,
    pub x_height: i16,
    pub names: BTreeMap<u16, String>,
    pub cmap: BTreeMap<u32, u16>,
    pub widths: Vec<u16>,
    pub variable_axes: BTreeMap<String, (f32, f32, f32)>,
    pub family: String,
    pub style: String,
    pub full_name: String,
    pub version: String,
    pub license: String,
    pub credit: String,
}

impl Font {
    /// Read a font from bytes.  The kind comes from the first four bytes.
    pub fn from_bytes(data: &[u8]) -> Result<Self, FontError> {
        if data.len() > MAX_FONT_BYTES {
            return Err(FontError("the font file is too large".into()));
        }
        let signature = data.get(0..4).unwrap_or(&[]);
        let (tables, container) = if signature == b"wOF2" {
            (woff2_tables(data)?, "woff2".to_string())
        } else if signature == b"wOFF" {
            (woff_tables(data)?, "woff".to_string())
        } else if signature == b"\x00\x01\x00\x00" || signature == b"true" || signature == b"OTTO" {
            (sfnt_tables(data)?, "sfnt".to_string())
        } else if signature == b"ttcf" {
            return Err(FontError(
                "TrueType collections (.ttc) are not supported; give one font file".into(),
            ));
        } else {
            return Err(FontError(format!(
                "not a font file: {:?}",
                String::from_utf8_lossy(signature)
            )));
        };

        let head = tables.get("head").map(Vec::as_slice).unwrap_or(&[]);
        if head.len() < 54 {
            return Err(FontError("no head table".into()));
        }
        let units_per_em = be_u16(head, 18).unwrap_or(0).max(1);
        let mac_style = be_u16(head, 44).unwrap_or(0);

        let hhea = tables.get("hhea").map(Vec::as_slice).unwrap_or(&[]);
        if hhea.len() < 36 {
            return Err(FontError("no hhea table".into()));
        }
        let ascender = be_i16(hhea, 4).unwrap_or(0);
        let descender = be_i16(hhea, 6).unwrap_or(0);
        let line_gap = be_i16(hhea, 8).unwrap_or(0);
        let num_metrics = be_u16(hhea, 34).unwrap_or(0);

        let maxp = tables.get("maxp").map(Vec::as_slice).unwrap_or(&[]);
        let num_glyphs = if maxp.len() >= 6 {
            be_u16(maxp, 4).unwrap_or(0)
        } else {
            0
        };
        let mut os2_version = 0u16;
        let mut weight_class = 400u16;
        let mut width_class = 5u16;
        let mut typo_ascender = ascender;
        let mut typo_descender = descender;
        let mut typo_line_gap = line_gap;
        let mut cap_height = 0i16;
        let mut x_height = 0i16;
        let os2 = tables.get("OS/2").map(Vec::as_slice).unwrap_or(&[]);
        if os2.len() >= 78 {
            os2_version = be_u16(os2, 0).unwrap_or(0);
            weight_class = be_u16(os2, 4).unwrap_or(400);
            width_class = be_u16(os2, 6).unwrap_or(5);
            typo_ascender = be_i16(os2, 68).unwrap_or(ascender);
            typo_descender = be_i16(os2, 70).unwrap_or(descender);
            typo_line_gap = be_i16(os2, 72).unwrap_or(line_gap);
            if os2_version >= 2 && os2.len() >= 90 {
                x_height = be_i16(os2, 86).unwrap_or(0);
                cap_height = be_i16(os2, 88).unwrap_or(0);
            }
        }

        let names = name_records(tables.get("name").map(Vec::as_slice).unwrap_or(&[]));
        let cmap = cmap_map(tables.get("cmap").map(Vec::as_slice).unwrap_or(&[]));
        let widths = hmtx_widths(
            tables.get("hmtx").map(Vec::as_slice).unwrap_or(&[]),
            num_metrics as usize,
            num_glyphs as usize,
            &tables,
        );
        let variable_axes = read_fvar(tables.get("fvar").map(Vec::as_slice).unwrap_or(&[]));
        let family = names
            .get(&16)
            .or_else(|| names.get(&1))
            .cloned()
            .unwrap_or_else(|| "?".into());
        let style = names
            .get(&17)
            .or_else(|| names.get(&2))
            .cloned()
            .unwrap_or_else(|| "?".into());
        let full_name = names.get(&4).cloned().unwrap_or_else(|| "?".into());
        let version = names.get(&5).cloned().unwrap_or_default();
        let license = names.get(&13).cloned().unwrap_or_default();

        Ok(Self {
            tables,
            container,
            units_per_em,
            mac_style,
            ascender,
            descender,
            line_gap,
            num_metrics,
            num_glyphs,
            os2_version,
            weight_class,
            width_class,
            typo_ascender,
            typo_descender,
            typo_line_gap,
            cap_height,
            x_height,
            names,
            cmap,
            widths,
            variable_axes,
            family,
            style,
            full_name,
            version,
            credit: license.clone(),
            license,
        })
    }

    pub fn open(path: &Path) -> Result<Self, FontError> {
        let data = std::fs::read(path)
            .map_err(|error| FontError(format!("cannot read {}: {error}", path.display())))?;
        Self::from_bytes(&data)
    }

    /// Width of one character, in em units.
    pub fn advance(&self, ch: char) -> Option<f64> {
        let glyph = *self.cmap.get(&(ch as u32))? as usize;
        let width = *self.widths.get(glyph)?;
        Some(width as f64 / self.units_per_em as f64)
    }

    pub fn width_of(&self, text: &str) -> f64 {
        text.chars().filter_map(|ch| self.advance(ch)).sum()
    }

    /// Format-independent numbers.  All lengths are in em units.
    pub fn features(&self) -> BTreeMap<String, f64> {
        let upem = self.units_per_em as f64;
        let mut data = BTreeMap::new();
        let cap = if self.cap_height != 0 {
            self.cap_height as f64
        } else {
            0.7 * upem
        };
        let xh = if self.x_height != 0 {
            self.x_height as f64
        } else {
            0.5 * upem
        };
        data.insert("capHeight".into(), cap / upem);
        data.insert("xHeight".into(), xh / upem);
        data.insert("ascender".into(), self.typo_ascender as f64 / upem);
        data.insert("descender".into(), self.typo_descender as f64 / upem);
        data.insert("lineGap".into(), self.typo_line_gap as f64 / upem);
        data.insert("weight".into(), self.weight_class as f64 / 400.0);
        data.insert("widthClass".into(), self.width_class as f64 / 5.0);
        for ch in SAMPLE.chars() {
            if let Some(value) = self.advance(ch) {
                data.insert(format!("w:{ch}"), (value * 100_000.0).round() / 100_000.0);
            }
        }
        data
    }

    /// The short summary that goes into a report.
    pub fn summary(&self) -> serde_json::Value {
        serde_json::json!({
            "container": self.container,
            "family": self.family,
            "style": self.style,
            "fullName": self.full_name,
            "version": self.version,
            "license": self.license,
            "unitsPerEm": self.units_per_em,
            "weightClass": self.weight_class,
            "widthClass": self.width_class,
            "glyphs": self.num_glyphs,
            "variableAxes": self.variable_axes,
            "mappedCharacters": self.cmap.len(),
            "capHeight": self.cap_height,
            "xHeight": self.x_height,
            "ascender": self.typo_ascender,
            "descender": self.typo_descender,
            "lineGap": self.typo_line_gap,
        })
    }
}

fn read_fvar(blob: &[u8]) -> BTreeMap<String, (f32, f32, f32)> {
    let mut axes = BTreeMap::new();
    if blob.len() < 16 {
        return axes;
    }
    let axes_at = be_u16(blob, 4).unwrap_or(0) as usize;
    let axis_count = be_u16(blob, 8).unwrap_or(0) as usize;
    let axis_size = be_u16(blob, 10).unwrap_or(0) as usize;
    for index in 0..axis_count {
        let at = axes_at + index * axis_size;
        if at + 20 > blob.len() {
            break;
        }
        let Some(name) = tag(blob, at) else {
            continue;
        };
        let low = be_u32(blob, at + 4).unwrap_or(0) as i32 as f32 / 65536.0;
        let default = be_u32(blob, at + 8).unwrap_or(0) as i32 as f32 / 65536.0;
        let high = be_u32(blob, at + 12).unwrap_or(0) as i32 as f32 / 65536.0;
        axes.insert(name, (low, default, high));
    }
    axes
}

/// The width of one letter says little; the width ratio between two letters
/// says a lot.  These pairs are the strongest part of the fingerprint.
const PAIRS: [(&str, &str); 10] = [
    ("W", "H"),
    ("o", "H"),
    ("a", "o"),
    ("g", "o"),
    ("m", "H"),
    ("i", "H"),
    ("l", "i"),
    ("1", "H"),
    ("4", "H"),
    ("x", "o"),
];

pub fn shape_vector(features: &BTreeMap<String, f64>) -> BTreeMap<String, f64> {
    let mut vector = BTreeMap::new();
    for (left, right) in PAIRS {
        let a = features.get(&format!("w:{left}")).copied();
        let b = features.get(&format!("w:{right}")).copied();
        if let (Some(a), Some(b)) = (a, b) {
            if a != 0.0 && b != 0.0 {
                vector.insert(format!("{left}/{right}"), a / b);
            }
        }
    }
    for key in [
        "capHeight",
        "xHeight",
        "ascender",
        "descender",
        "lineGap",
        "weight",
        "widthClass",
    ] {
        if let Some(value) = features.get(key) {
            vector.insert(key.to_string(), *value);
        }
    }
    vector
}

pub fn distance(a: &BTreeMap<String, f64>, b: &BTreeMap<String, f64>) -> f64 {
    let mut total = 0.0;
    let mut count = 0usize;
    for (key, value) in a {
        let Some(other) = b.get(key) else {
            continue;
        };
        let weight = match key.as_str() {
            "weight" => 2.0,
            "widthClass" => 3.0,
            _ => 10.0,
        };
        total += ((value - other) * weight).powi(2);
        count += 1;
    }
    if count == 0 {
        f64::INFINITY
    } else {
        (total / count as f64).sqrt()
    }
}

/// One row of the reference database.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DbEntry {
    pub family: String,
    pub source: String,
    #[serde(default)]
    pub weight: u16,
    pub vector: BTreeMap<String, f64>,
    #[serde(default)]
    pub metrics: BTreeMap<String, f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Match {
    pub family: String,
    pub source: String,
    pub distance: f64,
}

/// Compare a font with the reference set and return the closest families.
pub fn identify(font: &Font, db: &[DbEntry], limit: usize) -> Vec<Match> {
    let target = shape_vector(&font.features());
    let mut scored: Vec<Match> = db
        .iter()
        .map(|entry| Match {
            family: entry.family.clone(),
            source: entry.source.clone(),
            distance: (distance(&target, &entry.vector) * 10_000.0).round() / 10_000.0,
        })
        .collect();
    scored.sort_by(|a, b| {
        a.distance
            .partial_cmp(&b.distance)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    scored.truncate(limit);
    scored
}

fn agent() -> ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT
        .get_or_init(|| {
            ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(30))
                .build()
        })
        .clone()
}

pub fn fetch_bytes(url: &str) -> Result<Vec<u8>, String> {
    let parsed = url::Url::parse(url).map_err(|error| format!("bad address: {error}"))?;
    if parsed.scheme() != "https" {
        return Err("only https downloads are allowed".into());
    }
    let response = agent()
        .get(url)
        .set("User-Agent", "Mozilla/4.0 (compatible)")
        .call()
        .map_err(|error| format!("{error}"))?;
    let mut data = Vec::new();
    response
        .into_reader()
        .take(MAX_FONT_BYTES as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|error| format!("cannot read the download: {error}"))?;
    if data.len() > MAX_FONT_BYTES {
        return Err("download is larger than 64 MB".into());
    }
    Ok(data)
}

pub fn google_css(family: &str) -> Result<String, String> {
    let encoded = family.replace(' ', "+");
    let url = format!("https://fonts.googleapis.com/css2?family={encoded}:wght@400;700");
    let response = agent()
        .get(&url)
        .set("User-Agent", "Mozilla/4.0 (compatible)")
        .call()
        .map_err(|error| format!("{error}"))?;
    let mut text = String::new();
    response
        .into_reader()
        .take(1024 * 1024)
        .read_to_string(&mut text)
        .map_err(|error| format!("cannot read the CSS: {error}"))?;
    Ok(text)
}

fn safe_cache_name(input: &str) -> String {
    input
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '.' || ch == '-' || ch == '_' {
                ch
            } else {
                '-'
            }
        })
        .collect()
}

/// Download the reference families and measure them.  The result is cached as
/// JSON so the next run is fast and needs no network.
pub fn build_db(families: &[&str], cache_dir: &Path) -> Vec<DbEntry> {
    let _ = std::fs::create_dir_all(cache_dir);
    let mut db = Vec::new();
    for family in families {
        let css = match google_css(family) {
            Ok(css) => css,
            Err(error) => {
                eprintln!("skip {family:<22} {error}");
                continue;
            }
        };
        // Pull out every normal, latin @font-face block, so each weight is
        // its own database row instead of only the first face.
        let Some(block_start) = css.find("@font-face") else {
            continue;
        };
        let blocks: Vec<&str> = css[block_start..]
            .split("@font-face")
            .skip(1)
            .filter_map(|part| part.split('}').next())
            .collect();
        let mut picked: Vec<(String, u16)> = Vec::new();
        for block in blocks {
            if let Some(style_at) = block.find("font-style:") {
                let style: String = block[style_at + 11..]
                    .trim_start()
                    .chars()
                    .take_while(|ch| ch.is_alphanumeric())
                    .collect();
                if style != "normal" {
                    continue;
                }
            }
            if let Some(range_at) = block.find("unicode-range:") {
                let range: String = block[range_at + 14..]
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .chars()
                    .filter(|ch| !ch.is_whitespace())
                    .collect();
                if !range.contains("U+0000-00FF") {
                    continue;
                }
            }
            let Some(url_at) = block.find("url(") else {
                continue;
            };
            let rest = &block[url_at + 4..];
            let Some(end) = rest.find(')') else {
                continue;
            };
            let url = rest[..end].trim().trim_matches(['"', '\'']).to_string();
            if !url.starts_with("https://") {
                continue;
            }
            let weight = block
                .find("font-weight:")
                .and_then(|at| {
                    block[at + 12..]
                        .trim_start()
                        .chars()
                        .take_while(|ch| ch.is_ascii_digit())
                        .collect::<String>()
                        .parse::<u16>()
                        .ok()
                })
                .unwrap_or(400);
            if !picked
                .iter()
                .any(|(old, old_weight)| *old == url && *old_weight == weight)
                && picked.len() < 8
            {
                picked.push((url, weight));
            }
        }
        for (url, weight) in picked {
            let suffix = url
                .split('?')
                .next()
                .and_then(|path| path.rsplit('.').next())
                .unwrap_or("ttf");
            let suffix = safe_cache_name(suffix);
            let tail: String = url
                .chars()
                .rev()
                .take(8)
                .collect::<Vec<char>>()
                .into_iter()
                .rev()
                .collect();
            let stem = safe_cache_name(&format!("{family}-{weight}-{tail}"));
            let blob_path = cache_dir.join(format!("{stem}.{suffix}"));
            let data = if blob_path.exists() {
                std::fs::read(&blob_path).unwrap_or_default()
            } else {
                match fetch_bytes(&url) {
                    Ok(data) => {
                        let _ = std::fs::write(&blob_path, &data);
                        data
                    }
                    Err(error) => {
                        eprintln!("skip {family:<22} {error}");
                        continue;
                    }
                }
            };
            let font = match Font::from_bytes(&data) {
                Ok(font) => font,
                Err(error) => {
                    eprintln!("skip {family:<22} {error}");
                    continue;
                }
            };
            let features = font.features();
            let mut metrics = BTreeMap::new();
            for key in ["capHeight", "xHeight", "ascender", "descender"] {
                if let Some(value) = features.get(key) {
                    metrics.insert(key.to_string(), *value);
                }
            }
            db.push(DbEntry {
                family: family.to_string(),
                source: "Google Fonts".into(),
                weight,
                vector: shape_vector(&features),
                metrics,
            });
            eprintln!("read  {family:<22} {}", blob_path.display());
        }
    }
    db
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes::learn;
    use crate::shapes::tests::line_of;
    use crate::trace::build_traced_font;
    use std::collections::BTreeMap;

    fn traced_font() -> Vec<u8> {
        let picture = line_of("ABC", 6, 10);
        let (mut known, tallest) = learn(&picture, "ABC").expect("learn");
        let base = known.values().map(|part| part.y1).max().unwrap_or(0) + 1;
        for part in known.values_mut() {
            part.baseline = base;
        }
        let sources = known
            .keys()
            .map(|ch| (*ch, "sample.png".to_string()))
            .collect();
        build_traced_font(
            &known,
            "Round Trip",
            700.0 / tallest as f64,
            780,
            -220,
            470,
            &sources,
        )
        .expect("font")
        .0
    }

    #[test]
    fn reads_a_font_it_wrote() {
        let font = Font::from_bytes(&traced_font()).expect("read");
        assert_eq!(font.container, "sfnt");
        assert_eq!(font.family, "Round Trip");
        assert_eq!(font.units_per_em, 1000);
        assert!(font.num_glyphs >= 4);
        assert!(font.advance('A').unwrap() > 0.0);
        assert!(font.advance('Z').is_none());
        assert_eq!(font.style, "Regular");
    }

    #[test]
    fn a_font_without_names_still_has_a_metric_vector() {
        let mut font = Font::from_bytes(&traced_font()).expect("read");
        font.family = "?".into();
        let vector = shape_vector(&font.features());
        assert!(vector.contains_key("ascender"));
        assert!(!vector.is_empty());
    }

    #[test]
    fn a_bad_file_is_refused() {
        assert!(Font::from_bytes(b"hello there").is_err());
        assert!(Font::from_bytes(&[0, 1, 0, 0]).is_err());
    }

    #[test]
    fn a_woff_table_cannot_unpack_past_its_declared_size() {
        use std::io::Write as _;
        let raw = vec![0u8; 10_000];
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&raw).expect("compress");
        let blob = encoder.finish().expect("finish");
        let mut woff = Vec::new();
        woff.extend_from_slice(b"wOFF");
        woff.extend_from_slice(&[0u8; 8]);
        woff.extend_from_slice(&1u16.to_be_bytes());
        woff.extend_from_slice(&[0u8; 26]);
        woff.extend_from_slice(b"cmap");
        woff.extend_from_slice(&64u32.to_be_bytes());
        woff.extend_from_slice(&(blob.len() as u32).to_be_bytes());
        woff.extend_from_slice(&500u32.to_be_bytes());
        woff.extend_from_slice(&0u32.to_be_bytes());
        woff.extend_from_slice(&blob);
        assert!(woff_tables(&woff).is_err());
    }

    #[test]
    fn identify_ranks_the_closest_entry() {
        let font = Font::from_bytes(&traced_font()).expect("read");
        let vector = shape_vector(&font.features());
        let mut other = vector.clone();
        other.insert("ascender".into(), 5.0);
        let db = vec![
            DbEntry {
                family: "Far".into(),
                source: "test".into(),
                weight: 400,
                vector: other,
                metrics: BTreeMap::new(),
            },
            DbEntry {
                family: "Close".into(),
                source: "test".into(),
                weight: 400,
                vector,
                metrics: BTreeMap::new(),
            },
        ];
        let matches = identify(&font, &db, 5);
        assert_eq!(matches[0].family, "Close");
        assert!(matches[0].distance < 0.0001);
    }
}
