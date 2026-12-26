//! Turn letter pixels into a TrueType font.
//!
//! Every outline in the font comes from the pixels of a picture.  No glyph is
//! copied from another font file.  The name table says which pictures gave the
//! letters, so the work can be checked.

use std::collections::{BTreeMap, HashMap};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::shapes::Part;

/// Fill the shape with rectangles.  One row of pixels gives one or more runs;
/// a run that repeats in the next row becomes one tall rectangle.
pub fn rectangles(part: &Part) -> Vec<(i32, i32, i32, i32)> {
    let mut rows: BTreeMap<i32, Vec<i32>> = BTreeMap::new();
    for &(x, y) in &part.points {
        rows.entry(y).or_default().push(x);
    }
    let mut runs: BTreeMap<i32, Vec<(i32, i32)>> = BTreeMap::new();
    for (y, mut xs) in rows {
        xs.sort_unstable();
        let mut found = Vec::new();
        let mut start = xs[0];
        let mut previous = xs[0];
        for &x in &xs[1..] {
            if x == previous + 1 {
                previous = x;
                continue;
            }
            found.push((start, previous + 1));
            start = x;
            previous = x;
        }
        found.push((start, previous + 1));
        runs.insert(y, found);
    }

    let mut boxes: Vec<(i32, i32, i32, i32)> = Vec::new();
    let mut open_boxes: HashMap<(i32, i32), usize> = HashMap::new();
    for (y, row_runs) in &runs {
        for &run in row_runs {
            if let Some(&number) = open_boxes.get(&run) {
                let (x0, top, x1, _bottom) = boxes[number];
                boxes[number] = (x0, top, x1, y + 1);
            } else {
                boxes.push((run.0, *y, run.1, y + 1));
                open_boxes.insert(run, boxes.len() - 1);
            }
        }
        open_boxes.retain(|run, _| row_runs.contains(run));
    }
    boxes
}

/// Turn the pixels into contours on the baseline, y up, in font units.
///
/// Neighbouring rectangles grow by one unit, so that their edges overlap.
/// Two edges that only touch leave a thin light line in some renderers.
pub fn outline(part: &Part, scale: f64, side: i32) -> Vec<Vec<(i32, i32)>> {
    let mut contours = Vec::new();
    for (x0, y0, x1, y1) in rectangles(part) {
        let left = (side as f64 + (x0 - part.x0) as f64 * scale).round() as i32 - 1;
        let right = (side as f64 + (x1 - part.x0) as f64 * scale).round() as i32 + 1;
        let bottom = ((part.baseline - y1) as f64 * scale).round() as i32 - 1;
        let top = ((part.baseline - y0) as f64 * scale).round() as i32 + 1;
        if right <= left || top <= bottom {
            continue;
        }
        contours.push(vec![
            (left, bottom),
            (right, bottom),
            (right, top),
            (left, top),
        ]);
    }
    contours
}

/// What the font contains, for the report and the manifest.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TracedInfo {
    pub family: String,
    pub glyphs: usize,
    pub characters: String,
    pub units_per_em: u16,
    pub ascender: i32,
    pub descender: i32,
    pub x_height: i32,
    pub sources: BTreeMap<String, String>,
}

/// Build a new TrueType font from the learned letters.
///
/// `scale` turns one picture pixel into font units.  `sources` maps each
/// letter to the picture that gave its best shape.
pub fn build_traced_font(
    letters: &BTreeMap<char, Part>,
    family: &str,
    scale: f64,
    ascender: i32,
    descender: i32,
    x_height: i32,
    sources: &BTreeMap<char, String>,
) -> Result<(Vec<u8>, TracedInfo), String> {
    if family.trim().is_empty() {
        return Err("the family name is empty".into());
    }
    let upem: u16 = 1000;
    let cap: i32 = 700;
    let side: i32 = 60;

    // .notdef is a hollow box.  The outer outline turns one way and the
    // inside turns the other way, so the middle stays open.
    let notdef = vec![
        vec![(60, -20), (440, -20), (440, 700), (60, 700)],
        vec![(120, 40), (120, 640), (380, 640), (380, 40)],
    ];
    let mut glyphs: Vec<Vec<Vec<(i32, i32)>>> = vec![notdef];
    let mut advances: Vec<u16> = vec![(upem as f64 * 0.5).round() as u16];
    let mut mapping: BTreeMap<u16, u16> = BTreeMap::new();
    let mut used = String::new();

    // A space first, then every letter in code-point order.
    let mut order: Vec<char> = vec![' '];
    let mut sorted: Vec<char> = letters.keys().copied().collect();
    sorted.sort_unstable();
    for ch in sorted {
        if ch != ' ' {
            order.push(ch);
        }
    }

    for ch in order {
        if ch == ' ' {
            glyphs.push(Vec::new());
            advances.push((upem as f64 * 0.32).round() as u16);
            mapping.insert(0x20, (glyphs.len() - 1) as u16);
            used.push(' ');
            continue;
        }
        let Some(part) = letters.get(&ch) else {
            continue;
        };
        let contours = outline(part, scale, side);
        if contours.is_empty() {
            continue;
        }
        glyphs.push(contours);
        let advance = ((part.width() as f64 * scale).round() as i32 + 2 * side).max(0) as u16;
        advances.push(advance);
        if let Ok(code) = u16::try_from(ch as u32) {
            mapping.insert(code, (glyphs.len() - 1) as u16);
            used.push(ch);
        }
    }
    if glyphs.len() <= 2 {
        return Err("none of the learned letters could be traced".into());
    }

    let mut glyf: Vec<u8> = Vec::new();
    let mut loca: Vec<u32> = vec![0];
    let mut max_points = 0usize;
    let mut max_contours = 0usize;
    for contours in &glyphs {
        glyf.extend_from_slice(&glyph_bytes(contours));
        while glyf.len() % 4 != 0 {
            glyf.push(0);
        }
        loca.push(glyf.len() as u32);
        max_points = max_points.max(contours.iter().map(Vec::len).sum::<usize>());
        max_contours = max_contours.max(contours.len());
    }

    let bearings: Vec<i32> = glyphs
        .iter()
        .map(|contours| {
            contours
                .iter()
                .flat_map(|contour| contour.iter().map(|&(x, _)| x))
                .min()
                .unwrap_or(0)
        })
        .collect();
    let all_x: Vec<i32> = glyphs
        .iter()
        .flat_map(|contours| contours.iter().flatten().map(|&(x, _)| x))
        .collect();
    let all_y: Vec<i32> = glyphs
        .iter()
        .flat_map(|contours| contours.iter().flatten().map(|&(_, y)| y))
        .collect();
    let x_min = all_x.iter().copied().min().unwrap_or(0) as i16;
    let x_max = all_x.iter().copied().max().unwrap_or(0) as i16;
    let y_min = all_y.iter().copied().min().unwrap_or(0) as i16;
    let y_max = all_y.iter().copied().max().unwrap_or(0) as i16;

    let mut hmtx = Vec::with_capacity(glyphs.len() * 4);
    for (advance, bearing) in advances.iter().zip(bearings.iter()) {
        hmtx.extend_from_slice(&advance.to_be_bytes());
        hmtx.extend_from_slice(&(*bearing as i16).to_be_bytes());
    }

    let max_advance = advances.iter().copied().max().unwrap_or(0);
    let min_bearing = bearings.iter().copied().min().unwrap_or(0) as i16;
    let mut hhea = Vec::new();
    hhea.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea.extend_from_slice(&(ascender as i16).to_be_bytes());
    hhea.extend_from_slice(&(descender as i16).to_be_bytes());
    hhea.extend_from_slice(&0i16.to_be_bytes());
    hhea.extend_from_slice(&max_advance.to_be_bytes());
    hhea.extend_from_slice(&min_bearing.to_be_bytes());
    hhea.extend_from_slice(&0i16.to_be_bytes());
    hhea.extend_from_slice(&(x_max as i16).to_be_bytes());
    for value in [1i16, 0, 0, 0, 0, 0, 0, 0] {
        hhea.extend_from_slice(&value.to_be_bytes());
    }
    hhea.extend_from_slice(&(glyphs.len() as u16).to_be_bytes());

    let mut maxp = Vec::new();
    maxp.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    maxp.extend_from_slice(&(glyphs.len() as u16).to_be_bytes());
    maxp.extend_from_slice(&(max_points.min(65535) as u16).to_be_bytes());
    maxp.extend_from_slice(&(max_contours.min(65535) as u16).to_be_bytes());
    for _ in 0..10 {
        maxp.extend_from_slice(&0u16.to_be_bytes());
    }

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_secs() as i64)
        .unwrap_or(0)
        + 2_082_844_800;
    let mut head = Vec::new();
    head.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    head.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    head.extend_from_slice(&0u32.to_be_bytes()); // checkSumAdjustment
    head.extend_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head.extend_from_slice(&0x000Bu16.to_be_bytes());
    head.extend_from_slice(&upem.to_be_bytes());
    head.extend_from_slice(&now.to_be_bytes());
    head.extend_from_slice(&now.to_be_bytes());
    head.extend_from_slice(&x_min.to_be_bytes());
    head.extend_from_slice(&y_min.to_be_bytes());
    head.extend_from_slice(&x_max.to_be_bytes());
    head.extend_from_slice(&y_max.to_be_bytes());
    head.extend_from_slice(&0u16.to_be_bytes()); // macStyle
    head.extend_from_slice(&8u16.to_be_bytes()); // lowestRecPPEM
    head.extend_from_slice(&2i16.to_be_bytes()); // fontDirectionHint
    head.extend_from_slice(&1i16.to_be_bytes()); // indexToLocFormat
    head.extend_from_slice(&0i16.to_be_bytes()); // glyphDataFormat

    let mut post = Vec::new();
    post.extend_from_slice(&0x0003_0000u32.to_be_bytes());
    for _ in 0..8 {
        post.extend_from_slice(&0u32.to_be_bytes());
    }

    let average = if advances.is_empty() {
        0
    } else {
        (advances.iter().map(|&value| value as i64).sum::<i64>() / advances.len() as i64) as i16
    };
    let mut os2 = Vec::new();
    os2.extend_from_slice(&4u16.to_be_bytes());
    os2.extend_from_slice(&average.to_be_bytes());
    os2.extend_from_slice(&400u16.to_be_bytes());
    os2.extend_from_slice(&5u16.to_be_bytes());
    os2.extend_from_slice(&0u16.to_be_bytes());
    for value in [
        ascender,
        ascender,
        0,
        (upem as f64 * 0.075).round() as i32,
        ascender,
        ascender,
        0,
        (upem as f64 * 0.35).round() as i32,
        (upem as f64 * 0.05).round() as i32,
        (x_height as f64 * 0.6).round() as i32,
    ] {
        os2.extend_from_slice(&(value as i16).to_be_bytes());
    }
    os2.extend_from_slice(&0i16.to_be_bytes()); // sFamilyClass
    os2.extend_from_slice(&[0u8; 10]); // panose
    os2.extend_from_slice(&1u32.to_be_bytes());
    for _ in 0..3 {
        os2.extend_from_slice(&0u32.to_be_bytes());
    }
    os2.extend_from_slice(b"LIVM");
    os2.extend_from_slice(&0x40u16.to_be_bytes());
    os2.extend_from_slice(&mapping.keys().copied().min().unwrap_or(0).to_be_bytes());
    os2.extend_from_slice(&mapping.keys().copied().max().unwrap_or(0).to_be_bytes());
    os2.extend_from_slice(&(ascender as i16).to_be_bytes());
    os2.extend_from_slice(&(descender as i16).to_be_bytes());
    os2.extend_from_slice(&0i16.to_be_bytes());
    os2.extend_from_slice(&(cap.min(65535) as u16).to_be_bytes());
    os2.extend_from_slice(&(descender.abs().min(65535) as u16).to_be_bytes());
    os2.extend_from_slice(&1u32.to_be_bytes());
    os2.extend_from_slice(&0u32.to_be_bytes());
    os2.extend_from_slice(&(x_height as i16).to_be_bytes());
    os2.extend_from_slice(&(cap as i16).to_be_bytes());
    os2.extend_from_slice(&0u16.to_be_bytes());
    os2.extend_from_slice(&32u16.to_be_bytes());
    os2.extend_from_slice(&2u16.to_be_bytes());

    let source_list: Vec<String> = {
        let mut names: Vec<String> = sources.values().cloned().collect();
        names.sort();
        names.dedup();
        names
    };
    let credit = format!(
        "The letter shapes in this file were traced from pictures.  Sources: {}.  \
         No outline comes from another font file.",
        source_list.join(", ")
    );
    let clean_family: String = family.chars().filter(|ch| ch.is_alphanumeric()).collect();
    let postscript = if clean_family.is_empty() {
        "Traced-Regular".to_string()
    } else {
        format!("{clean_family}-Regular")
    };
    let mut names: BTreeMap<u16, String> = BTreeMap::new();
    names.insert(0, "Traced by fontkit (Rust)".into());
    names.insert(1, family.to_string());
    names.insert(2, "Regular".into());
    names.insert(3, format!("{family} Regular"));
    names.insert(4, format!("{family} Regular"));
    names.insert(5, "Version 1.0".into());
    names.insert(6, postscript);
    names.insert(13, credit);
    names.insert(14, "https://opensource.org/license/mit".into());

    let mut tables: BTreeMap<&'static str, Vec<u8>> = BTreeMap::new();
    tables.insert("OS/2", os2);
    tables.insert("cmap", cmap_table(&mapping));
    tables.insert("glyf", glyf);
    tables.insert("head", head);
    tables.insert("hhea", hhea);
    tables.insert("hmtx", hmtx);
    tables.insert("loca", {
        let mut table = Vec::with_capacity(loca.len() * 4);
        for offset in &loca {
            table.extend_from_slice(&offset.to_be_bytes());
        }
        table
    });
    tables.insert("maxp", maxp);
    tables.insert("name", build_name(&names));
    tables.insert("post", post);

    let source_map: BTreeMap<String, String> = sources
        .iter()
        .map(|(ch, name)| (ch.to_string(), name.clone()))
        .collect();
    let info = TracedInfo {
        family: family.to_string(),
        glyphs: glyphs.len(),
        characters: used,
        units_per_em: upem,
        ascender,
        descender,
        x_height,
        sources: source_map,
    };
    Ok((build_sfnt(&tables), info))
}

/// A trueType glyph record: contours in, bytes out.
pub fn glyph_bytes(contours: &[Vec<(i32, i32)>]) -> Vec<u8> {
    if contours.is_empty() {
        return Vec::new();
    }
    let mut points: Vec<(i32, i32)> = Vec::new();
    let mut ends: Vec<u16> = Vec::new();
    for contour in contours {
        points.extend_from_slice(contour);
        ends.push((points.len() - 1) as u16);
    }
    let xs: Vec<i32> = points.iter().map(|&(x, _)| x).collect();
    let ys: Vec<i32> = points.iter().map(|&(_, y)| y).collect();
    let mut body = Vec::new();
    body.extend_from_slice(&(contours.len() as i16).to_be_bytes());
    body.extend_from_slice(&(xs.iter().copied().min().unwrap_or(0) as i16).to_be_bytes());
    body.extend_from_slice(&(ys.iter().copied().min().unwrap_or(0) as i16).to_be_bytes());
    body.extend_from_slice(&(xs.iter().copied().max().unwrap_or(0) as i16).to_be_bytes());
    body.extend_from_slice(&(ys.iter().copied().max().unwrap_or(0) as i16).to_be_bytes());
    for end in &ends {
        body.extend_from_slice(&end.to_be_bytes());
    }
    body.extend_from_slice(&0u16.to_be_bytes()); // instructionLength
    body.resize(body.len() + points.len(), 0x01u8); // on-curve flags
    let mut px = 0i32;
    for &x in &xs {
        body.extend_from_slice(&((x - px) as i16).to_be_bytes());
        px = x;
    }
    let mut py = 0i32;
    for &y in &ys {
        body.extend_from_slice(&((y - py) as i16).to_be_bytes());
        py = y;
    }
    if body.len() % 2 != 0 {
        body.push(0);
    }
    body
}

/// cmap format 4, which every macOS and Windows system reads.
pub fn cmap_table(mapping: &BTreeMap<u16, u16>) -> Vec<u8> {
    let mut segments: Vec<(u16, u16, u16)> = Vec::new();
    for (&code, &glyph) in mapping {
        if code < 0xFFFF {
            segments.push((code, code, glyph.wrapping_sub(code)));
        }
    }
    segments.push((0xFFFF, 0xFFFF, 1));
    let count = segments.len() as u16;
    let mut power: u16 = 1;
    while power * 2 <= count {
        power *= 2;
    }
    let search_range = 2 * power;
    let entry_selector = (power as f64).log2().floor() as u16;
    let range_shift = count * 2 - search_range;
    let length = 16 + 8 * count;

    let mut body = Vec::new();
    for (_, end, _) in &segments {
        body.extend_from_slice(&end.to_be_bytes());
    }
    body.extend_from_slice(&0u16.to_be_bytes());
    for (start, _, _) in &segments {
        body.extend_from_slice(&start.to_be_bytes());
    }
    for (_, _, delta) in &segments {
        body.extend_from_slice(&delta.to_be_bytes());
    }
    for _ in 0..count {
        body.extend_from_slice(&0u16.to_be_bytes());
    }
    let mut sub = Vec::new();
    sub.extend_from_slice(&4u16.to_be_bytes());
    sub.extend_from_slice(&length.to_be_bytes());
    sub.extend_from_slice(&0u16.to_be_bytes());
    sub.extend_from_slice(&(count * 2).to_be_bytes());
    sub.extend_from_slice(&search_range.to_be_bytes());
    sub.extend_from_slice(&entry_selector.to_be_bytes());
    sub.extend_from_slice(&range_shift.to_be_bytes());
    sub.extend_from_slice(&body);

    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&3u16.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&12u32.to_be_bytes());
    out.extend_from_slice(&sub);
    out
}

/// The name table, with UTF-16BE strings for macOS and Windows.
pub fn build_name(entries: &BTreeMap<u16, String>) -> Vec<u8> {
    let mut records = Vec::new();
    let mut strings: Vec<u8> = Vec::new();
    for (&name_id, text) in entries {
        let raw: Vec<u8> = text
            .encode_utf16()
            .flat_map(|unit| unit.to_be_bytes())
            .collect();
        let offset = strings.len() as u16;
        records.extend_from_slice(&3u16.to_be_bytes()); // platform: Windows
        records.extend_from_slice(&1u16.to_be_bytes()); // encoding: Unicode BMP
        records.extend_from_slice(&0x0409u16.to_be_bytes()); // language: English (US)
        records.extend_from_slice(&name_id.to_be_bytes());
        records.extend_from_slice(&(raw.len() as u16).to_be_bytes());
        records.extend_from_slice(&offset.to_be_bytes());
        strings.extend_from_slice(&raw);
    }
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_be_bytes());
    out.extend_from_slice(&(6 + 12 * entries.len() as u16).to_be_bytes());
    out.extend_from_slice(&records);
    out.extend_from_slice(&strings);
    out
}

/// The TrueType checksum: the sum of all big-endian 32-bit words.
/// The tail is padded in a small stack buffer, so no copy of the data is made.
pub fn checksum(data: &[u8]) -> u32 {
    let mut total: u32 = 0;
    let mut chunks = data.chunks_exact(4);
    for chunk in &mut chunks {
        total = total.wrapping_add(u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    let rest = chunks.remainder();
    if !rest.is_empty() {
        let mut tail = [0u8; 4];
        tail[..rest.len()].copy_from_slice(rest);
        total = total.wrapping_add(u32::from_be_bytes(tail));
    }
    total
}

/// Assemble the tables into one sfnt file and fix the head checksum.
pub fn build_sfnt(tables: &BTreeMap<&'static str, Vec<u8>>) -> Vec<u8> {
    let count = tables.len() as u16;
    let mut entry_selector: u16 = 1;
    while (1u32 << (entry_selector + 1)) <= count as u32 {
        entry_selector += 1;
    }
    let search_range = (1u32 << entry_selector) * 16;
    let range_shift = count as u32 * 16 - search_range;

    let mut header = Vec::new();
    header.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    header.extend_from_slice(&count.to_be_bytes());
    header.extend_from_slice(&(search_range.min(65535) as u16).to_be_bytes());
    header.extend_from_slice(&entry_selector.to_be_bytes());
    header.extend_from_slice(&(range_shift.min(65535) as u16).to_be_bytes());

    let mut offset = 12 + 16 * count as usize;
    let mut records = Vec::new();
    let mut body = Vec::new();
    let mut offsets: BTreeMap<&'static str, usize> = BTreeMap::new();
    for (tag, data) in tables {
        records.extend_from_slice(tag.as_bytes());
        records.extend_from_slice(&checksum(data).to_be_bytes());
        records.extend_from_slice(&(offset as u32).to_be_bytes());
        records.extend_from_slice(&(data.len() as u32).to_be_bytes());
        offsets.insert(tag, offset);
        body.extend_from_slice(data);
        let padding = (4 - data.len() % 4) % 4;
        body.extend(std::iter::repeat(0u8).take(padding));
        offset += data.len() + padding;
    }
    let mut font = header;
    font.extend_from_slice(&records);
    font.extend_from_slice(&body);
    let total = checksum(&font);
    let adjust = 0xB1B0_AFBAu32.wrapping_sub(total);
    if let Some(&head_at) = offsets.get("head") {
        if head_at + 12 <= font.len() {
            font[head_at + 8..head_at + 12].copy_from_slice(&adjust.to_be_bytes());
        }
    }
    font
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes::tests::line_of;
    use crate::shapes::{learn, Part};

    #[test]
    fn rectangles_merge_vertically_and_keep_a_hole_open() {
        let block = Part::new(
            0,
            0,
            3,
            2,
            (0..3).flat_map(|y| (0..4).map(move |x| (x, y))).collect(),
        );
        assert_eq!(rectangles(&block), vec![(0, 0, 4, 3)]);

        let points: Vec<(i32, i32)> = (0..3)
            .flat_map(|y| (0..3).map(move |x| (x, y)))
            .filter(|&(x, y)| !(x == 1 && y == 1))
            .collect();
        let ring = Part::new(0, 0, 2, 2, points);
        assert_eq!(rectangles(&ring).len(), 4);
    }

    #[test]
    fn an_outline_sits_on_its_own_baseline() {
        let mut block = Part::new(
            0,
            90,
            5,
            107,
            (90..108)
                .flat_map(|y| (0..6).map(move |x| (x, y)))
                .collect(),
        );
        block.baseline = 108;
        let contours = outline(&block, 20.0, 60);
        assert_eq!(contours.len(), 1);
        let ys: Vec<i32> = contours[0].iter().map(|&(_, y)| y).collect();
        assert_eq!(*ys.iter().min().unwrap(), -1);
        assert_eq!(*ys.iter().max().unwrap(), 361);
    }

    #[test]
    fn a_font_holds_the_letters_it_found() {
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
        let (data, info) = build_traced_font(
            &known,
            "Test Traced",
            700.0 / tallest as f64,
            780,
            -220,
            470,
            &sources,
        )
        .expect("font");
        assert!(data.starts_with(&[0, 1, 0, 0]));
        assert_eq!(info.family, "Test Traced");
        assert_eq!(info.characters, " ABC");
        let font = crate::font::Font::from_bytes(&data).expect("read back");
        assert_eq!(font.family, "Test Traced");
        for ch in "ABC".chars() {
            assert!(font.cmap.contains_key(&(ch as u32)));
        }
        assert!(font.cmap.contains_key(&0x20));
    }

    #[test]
    fn missing_letters_are_not_in_the_cmap() {
        let picture = line_of("A", 6, 10);
        let (mut known, tallest) = learn(&picture, "A").expect("learn");
        let base = known.values().map(|part| part.y1).max().unwrap_or(0) + 1;
        for part in known.values_mut() {
            part.baseline = base;
        }
        let (data, _info) = build_traced_font(
            &known,
            "Box Test",
            700.0 / tallest as f64,
            780,
            -220,
            470,
            &BTreeMap::from([('A', "a.png".to_string())]),
        )
        .expect("font");
        let font = crate::font::Font::from_bytes(&data).expect("read back");
        assert!(!font.cmap.contains_key(&('X' as u32)));
    }

    #[test]
    fn the_font_names_its_sources() {
        let picture = line_of("A", 6, 10);
        let (mut known, tallest) = learn(&picture, "A").expect("learn");
        let base = known.values().map(|part| part.y1).max().unwrap_or(0) + 1;
        for part in known.values_mut() {
            part.baseline = base;
        }
        let (data, _) = build_traced_font(
            &known,
            "One Letter",
            700.0 / tallest as f64,
            780,
            -220,
            470,
            &BTreeMap::from([('A', "wallpaper.jpg".to_string())]),
        )
        .expect("font");
        let font = crate::font::Font::from_bytes(&data).expect("read back");
        assert!(font.credit.contains("wallpaper.jpg"));
    }
}
