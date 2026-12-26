//! Find lines of text in a picture and recognise their letters.
//!
//! Text may be darker than the paper or brighter than the sky.  The tool tries
//! several ways to split the picture into ink and background, keeps the split
//! that reads the most letters, and compares each letter with the sample by a
//! small grey "fingerprint" of its shape.

use std::collections::BTreeMap;

use crate::image::Picture;

pub const GRID_W: usize = 16;
pub const GRID_H: usize = 24;
pub const MIN_HEIGHT: i32 = 6;
pub const MIN_AREA: usize = 12;
pub const ACCEPT: f64 = 0.40;

/// One shape.  After the tool finds the text, each shape is one letter.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
    pub points: Vec<(i32, i32)>,
    pub grid: Vec<f32>,
    pub holes: i32,
    /// The edge below the last pixel row of this letter's line in its picture.
    pub baseline: i32,
}

impl Part {
    pub fn new(x0: i32, y0: i32, x1: i32, y1: i32, points: Vec<(i32, i32)>) -> Self {
        Self {
            x0,
            y0,
            x1,
            y1,
            points,
            grid: Vec::new(),
            holes: 0,
            baseline: 0,
        }
    }

    #[inline]
    pub fn width(&self) -> i32 {
        self.x1 - self.x0 + 1
    }

    #[inline]
    pub fn height(&self) -> i32 {
        self.y1 - self.y0 + 1
    }

    #[inline]
    pub fn aspect(&self) -> f64 {
        self.width() as f64 / self.height().max(1) as f64
    }
}

/// Otsu's split: the brightness level that best separates two groups.
pub fn otsu(gray: &[u8]) -> u8 {
    let mut counts = [0usize; 256];
    for &value in gray {
        counts[value as usize] += 1;
    }
    let total = gray.len();
    if total == 0 {
        return 128;
    }
    let every: f64 = counts
        .iter()
        .enumerate()
        .map(|(value, &count)| value as f64 * count as f64)
        .sum();
    let mut best = -1.0f64;
    let mut level = 128u8;
    let mut behind = 0usize;
    let mut behind_sum = 0.0f64;
    for (value, &count) in counts.iter().enumerate() {
        behind += count;
        if behind == 0 {
            continue;
        }
        let ahead = total - behind;
        if ahead == 0 {
            break;
        }
        behind_sum += value as f64 * count as f64;
        let mean_behind = behind_sum / behind as f64;
        let mean_ahead = (every - behind_sum) / ahead as f64;
        let score = behind as f64 * ahead as f64 * (mean_behind - mean_ahead).powi(2);
        if score > best {
            best = score;
            level = value as u8;
        }
    }
    level
}

/// 1 where a letter may be.  Text is usually the smaller part of a picture.
pub fn ink_mask(picture: &Picture) -> Vec<u8> {
    let level = otsu(&picture.gray);
    let mut dark: Vec<u8> = picture
        .gray
        .iter()
        .map(|&value| u8::from(value <= level))
        .collect();
    let ink: usize = dark.iter().map(|&value| value as usize).sum();
    if ink > dark.len() / 2 {
        for value in &mut dark {
            *value = 1 - *value;
        }
    }
    dark
}

/// Brightness levels to try, from the Otsu split outwards.
///
/// One split is enough for dark letters on paper.  White letters on a blue sky
/// need a second split inside the bright side.  The steps above that split
/// part letters that a soft edge joined at the lower level.
pub fn split_levels(gray: &[u8]) -> Vec<u8> {
    let low = otsu(gray);
    let mut levels = vec![low];
    for inside in [true, false] {
        let side: Vec<u8> = gray
            .iter()
            .copied()
            .filter(|&value| (value > low) == inside)
            .collect();
        if side.len() < 32 || side.len() >= gray.len() {
            continue;
        }
        let base = otsu(&side) as f64;
        let edge = if inside {
            *side.iter().max().unwrap_or(&0) as f64
        } else {
            *side.iter().min().unwrap_or(&0) as f64
        };
        levels.push(base as u8);
        for step in [0.25f64, 0.5, 0.75] {
            levels.push((base + (edge - base) * step).round() as u8);
        }
    }
    let mut ordered = Vec::new();
    for level in levels {
        let level = level.clamp(1, 254);
        if !ordered.contains(&level) {
            ordered.push(level);
        }
    }
    ordered
}

/// Every good way to split the picture into letters and background.
/// Each level is tried both ways.  A side that covers most of the picture is
/// dropped, because a line of letters is never that large.
pub fn guess_masks(picture: &Picture) -> Vec<Vec<u8>> {
    let gray = &picture.gray;
    let total = gray.len() as f64;
    let mut masks = Vec::new();
    for level in split_levels(gray) {
        for bright in [false, true] {
            let mask: Vec<u8> = gray
                .iter()
                .map(|&value| u8::from((value > level) == bright))
                .collect();
            let share: f64 = mask.iter().map(|&value| value as f64).sum::<f64>() / total;
            if share > 0.0005 && share < 0.5 {
                masks.push(mask);
            }
        }
    }
    masks
}

/// Find the shapes and the lines of text in a picture.
///
/// Text may be darker or brighter than the background, so the tool tries each
/// split and keeps the one that reads the most letters.  When `want` is set, a
/// line with that many letters wins at once.
pub fn find_text(picture: &Picture, want: usize) -> (Vec<Part>, Vec<Vec<Part>>) {
    let mut best_parts = Vec::new();
    let mut best_lines: Vec<Vec<Part>> = Vec::new();
    let mut best_key: Option<(i64, i64)> = None;
    for (tried, mask) in guess_masks(picture).into_iter().enumerate() {
        if tried >= 12 {
            break;
        }
        let parts = components(&mask, picture.width, picture.height);
        if parts.len() < 3 {
            continue;
        }
        let lines: Vec<Vec<Part>> = text_lines(&parts, picture)
            .into_iter()
            .filter(|line| (3..=30).contains(&line.len()))
            .collect();
        let count: usize = lines.iter().map(Vec::len).sum();
        if count == 0 {
            continue;
        }
        if want > 0 {
            if let Some(line) = lines.iter().find(|line| line.len() == want) {
                return (parts, vec![line.clone()]);
            }
        }
        let key = if want > 0 {
            (-((count as i64 - want as i64).abs()), -(parts.len() as i64))
        } else {
            (-(count as i64), -(parts.len() as i64))
        };
        if best_key.map(|best| key > best).unwrap_or(true) {
            best_key = Some(key);
            best_parts = parts;
            best_lines = lines;
        }
    }
    if best_lines.is_empty() {
        let mask = ink_mask(picture);
        return (components(&mask, picture.width, picture.height), Vec::new());
    }
    (best_parts, best_lines)
}

/// Find connected shapes in a mask.  Eight neighbours count as touching.
pub fn components(mask: &[u8], width: usize, height: usize) -> Vec<Part> {
    components_with(mask, width, height, MIN_AREA, MIN_HEIGHT)
}

fn components_with(
    mask: &[u8],
    width: usize,
    height: usize,
    min_area: usize,
    min_height: i32,
) -> Vec<Part> {
    if mask.len() != width * height || width == 0 || height == 0 {
        return Vec::new();
    }
    let mut seen = vec![0u8; width * height];
    let mut parts = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    for start in 0..width * height {
        if mask[start] == 0 || seen[start] != 0 {
            continue;
        }
        seen[start] = 1;
        stack.push(start);
        let mut points: Vec<(i32, i32)> = Vec::new();
        let mut x0 = width as i32;
        let mut y0 = height as i32;
        let mut x1 = 0i32;
        let mut y1 = 0i32;
        while let Some(at) = stack.pop() {
            let x = (at % width) as i32;
            let y = (at / width) as i32;
            points.push((x, y));
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let nx = x + dx;
                    let ny = y + dy;
                    if nx < 0 || ny < 0 || nx >= width as i32 || ny >= height as i32 {
                        continue;
                    }
                    let near = ny as usize * width + nx as usize;
                    if mask[near] != 0 && seen[near] == 0 {
                        seen[near] = 1;
                        stack.push(near);
                    }
                }
            }
        }
        if points.len() >= min_area && y1 - y0 + 1 >= min_height {
            parts.push(Part::new(x0, y0, x1, y1, points));
        }
    }
    parts
}

fn median(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut ordered = values.to_vec();
    ordered.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    ordered[ordered.len() / 2]
}

/// Group shapes into lines that look like words.  This is a guess, so the
/// rules are strict: three or more shapes, one height, one baseline, no wide
/// gap and no shape as tall as the picture.
pub fn text_lines(parts: &[Part], picture: &Picture) -> Vec<Vec<Part>> {
    let mut usable: Vec<Part> = parts
        .iter()
        .filter(|part| {
            part.height() as f64 <= picture.height as f64 * 0.8
                && part.width() as f64 <= picture.width as f64 * 0.9
        })
        .cloned()
        .collect();
    if usable.len() < 3 {
        return Vec::new();
    }
    usable.sort_by_key(|part| (part.y1, part.x0));
    let mut groups: Vec<Vec<Part>> = Vec::new();
    for part in usable {
        let mut placed = false;
        for group in &mut groups {
            let last = group.last().expect("a group is never empty");
            let near = (part.y1 - last.y1).abs()
                <= (4.0f64).max(0.35 * part.height().max(last.height()) as f64) as i32;
            let alike = 0.5 * last.height() as f64 <= part.height() as f64
                && part.height() as f64 <= 2.0 * last.height() as f64;
            if near && alike {
                group.push(part.clone());
                placed = true;
                break;
            }
        }
        if !placed {
            groups.push(vec![part]);
        }
    }

    let mut lines = Vec::new();
    for group in groups {
        if group.len() < 3 {
            continue;
        }
        let height = median(
            &group
                .iter()
                .map(|part| part.height() as f64)
                .collect::<Vec<_>>(),
        );
        let mut same: Vec<Part> = group
            .into_iter()
            .filter(|part| {
                let h = part.height() as f64;
                0.55 * height <= h && h <= 1.8 * height
            })
            .collect();
        if same.len() < 3 {
            continue;
        }
        same.sort_by_key(|part| part.x0);
        let max_gap = same
            .windows(2)
            .map(|pair| (pair[1].x0 - pair[0].x1) as f64)
            .fold(0.0f64, f64::max);
        if max_gap > 3.0 * height {
            continue;
        }
        let first = same.first().expect("three shapes");
        let last = same.last().expect("three shapes");
        if (last.x1 - first.x0) as f64 <= 2.5 * height {
            continue;
        }
        lines.push(same);
    }
    lines.sort_by_key(|line| {
        (
            line.first().map(|part| part.y0).unwrap_or(0),
            line.first().map(|part| part.x0).unwrap_or(0),
        )
    });
    lines
}

/// The shape seen as a small picture.  Size is dropped, so an A in a large
/// wallpaper and an A in a small one look the same.
fn ink_mask_of(part: &Part) -> (usize, usize, Vec<u8>) {
    let width = part.width().max(1) as usize;
    let height = part.height().max(1) as usize;
    let mut mask = vec![0u8; width * height];
    for &(x, y) in &part.points {
        let ix = x - part.x0;
        let iy = y - part.y0;
        if ix >= 0 && iy >= 0 && (ix as usize) < width && (iy as usize) < height {
            mask[iy as usize * width + ix as usize] = 1;
        }
    }
    (width, height, mask)
}

pub fn grid_of(part: &mut Part) -> &[f32] {
    if part.grid.is_empty() {
        let (mask_width, mask_height, mask) = ink_mask_of(part);
        let mut grid = vec![0.0f32; GRID_W * GRID_H];
        let part_width = part.width().max(1) as f64;
        let part_height = part.height().max(1) as f64;
        for row in 0..GRID_H {
            let y0 = part.y0 as f64 + row as f64 * part_height / GRID_H as f64;
            let y1 = part.y0 as f64 + (row + 1) as f64 * part_height / GRID_H as f64;
            let y_start = y0.floor() as i32;
            let y_end = (y_start + 1).max(y1.floor() as i32);
            for column in 0..GRID_W {
                let x0 = part.x0 as f64 + column as f64 * part_width / GRID_W as f64;
                let x1 = part.x0 as f64 + (column + 1) as f64 * part_width / GRID_W as f64;
                let x_start = x0.floor() as i32;
                let x_end = (x_start + 1).max(x1.floor() as i32);
                let mut inside = 0i32;
                let mut covered = 0i32;
                for y in y_start..y_end {
                    let iy = y - part.y0;
                    if iy < 0 || iy as usize >= mask_height {
                        covered += (x_end - x_start).max(0);
                        continue;
                    }
                    for x in x_start..x_end {
                        covered += 1;
                        let ix = x - part.x0;
                        if ix >= 0
                            && (ix as usize) < mask_width
                            && mask[iy as usize * mask_width + ix as usize] != 0
                        {
                            inside += 1;
                        }
                    }
                }
                grid[row * GRID_W + column] = if covered > 0 {
                    inside as f32 / covered as f32
                } else {
                    0.0
                };
            }
        }
        part.holes = count_holes(part);
        part.grid = grid;
    }
    &part.grid
}

/// Background islands that are fully inside the shape: the two in B, one in o.
pub fn count_holes(part: &Part) -> i32 {
    let (part_width, part_height, ink) = ink_mask_of(part);
    let width = part_width as i32 + 2;
    let height = part_height as i32 + 2;
    let mut outside = vec![0u8; (width * height) as usize];
    let is_ink = |x: i32, y: i32| {
        let ix = x - 1;
        let iy = y - 1;
        ix >= 0
            && iy >= 0
            && (ix as usize) < part_width
            && (iy as usize) < part_height
            && ink[iy as usize * part_width + ix as usize] != 0
    };
    let mut stack: Vec<(i32, i32)> = vec![(0, 0)];
    outside[0] = 1;
    while let Some((x, y)) = stack.pop() {
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let nx = x + dx;
            let ny = y + dy;
            if nx < 0 || ny < 0 || nx >= width || ny >= height {
                continue;
            }
            let at = (ny * width + nx) as usize;
            if outside[at] == 0 && !is_ink(nx, ny) {
                outside[at] = 1;
                stack.push((nx, ny));
            }
        }
    }
    let mut holes = 0;
    for y in 1..height - 1 {
        for x in 1..width - 1 {
            let at = (y * width + x) as usize;
            if outside[at] != 0 || is_ink(x, y) {
                continue;
            }
            outside[at] = 1;
            holes += 1;
            let mut stack = vec![(x, y)];
            while let Some((cx, cy)) = stack.pop() {
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let nx = cx + dx;
                    let ny = cy + dy;
                    if nx < 0 || ny < 0 || nx >= width || ny >= height {
                        continue;
                    }
                    let near = (ny * width + nx) as usize;
                    if outside[near] == 0 && !is_ink(nx, ny) {
                        outside[near] = 1;
                        stack.push((nx, ny));
                    }
                }
            }
        }
    }
    holes
}

/// How different two shapes look.  `0` means they look the same.
pub fn distance(one: &mut Part, two: &mut Part) -> f64 {
    let diff = {
        let left = grid_of(one);
        let right = grid_of(two);
        left.iter()
            .zip(right.iter())
            .map(|(a, b)| (*a as f64 - *b as f64).abs())
            .sum::<f64>()
            / left.len().max(1) as f64
    };
    let aspect = (one.aspect().max(0.01) / two.aspect().max(0.01)).ln().abs();
    let holes = (one.holes - two.holes).abs();
    0.72 * diff + 0.20 * aspect.min(1.0) + 0.08 * holes.min(2) as f64 / 2.0
}

/// Pair each shape in the sample with a letter you typed.
/// It returns the known letters and the height of the tallest shape.
pub fn learn(picture: &Picture, text: &str) -> Result<(BTreeMap<char, Part>, i32), String> {
    let letters: Vec<char> = text.chars().filter(|ch| !ch.is_whitespace()).collect();
    if letters.is_empty() {
        return Err("--text is empty".into());
    }
    let (parts, lines) = find_text(picture, letters.len());
    let readers: Vec<Vec<Part>> = if lines.is_empty() {
        let mut sorted = parts;
        sorted.sort_by_key(|part| (part.y0, part.x0));
        vec![sorted]
    } else {
        lines
    };
    let ordered: Vec<Part> = readers.into_iter().flatten().collect();
    if ordered.len() != letters.len() {
        return Err(format!(
            "the sample has {} shapes but the text has {} letters.  Use a clean picture \
             with one line of letters and no joins.",
            ordered.len(),
            letters.len()
        ));
    }
    let tallest = ordered.iter().map(Part::height).max().unwrap_or(1).max(1);
    let mut known: BTreeMap<char, Part> = BTreeMap::new();
    for (part, ch) in ordered.into_iter().zip(letters.into_iter()) {
        known.entry(ch).or_insert(part);
    }
    Ok((known, tallest))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const SHAPES: [(char, [&str; 7]); 3] = [
        (
            'A',
            [
                "01110", "10001", "10001", "11111", "10001", "10001", "10001",
            ],
        ),
        (
            'B',
            [
                "11110", "10001", "10001", "11110", "10001", "10001", "11110",
            ],
        ),
        (
            'C',
            [
                "01111", "10000", "10000", "10000", "10000", "10000", "01111",
            ],
        ),
    ];

    /// Draw blocky letters, left to right, on a white picture.
    pub(crate) fn line_of(text: &str, scale: i32, gap: i32) -> Picture {
        let mut width = 0;
        for ch in text.chars() {
            let rows = SHAPES
                .iter()
                .find(|(letter, _)| *letter == ch)
                .expect("test letter")
                .1;
            width += rows[0].len() as i32 * scale + gap;
        }
        let height = 7 * scale + 20;
        let mut gray = vec![255u8; (width * height) as usize];
        let mut left = gap;
        for ch in text.chars() {
            let rows = SHAPES
                .iter()
                .find(|(letter, _)| *letter == ch)
                .expect("test letter")
                .1;
            for (row, bits) in rows.iter().enumerate() {
                for (column, bit) in bits.chars().enumerate() {
                    if bit != '1' {
                        continue;
                    }
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let x = left + column as i32 * scale + dx;
                            let y = 10 + row as i32 * scale + dy;
                            gray[(y * width + x) as usize] = 0;
                        }
                    }
                }
            }
            left += rows[0].len() as i32 * scale + gap;
        }
        Picture {
            width: width as usize,
            height: height as usize,
            gray,
        }
    }

    #[test]
    fn a_plain_block_has_no_text_line() {
        let mut gray = vec![255u8; 60 * 60];
        for y in 20..40 {
            for x in 20..40 {
                gray[y * 60 + x] = 0;
            }
        }
        let picture = Picture {
            width: 60,
            height: 60,
            gray,
        };
        let parts = components(&ink_mask(&picture), 60, 60);
        assert_eq!(parts.len(), 1);
        assert!(text_lines(&parts, &picture).is_empty());
    }

    #[test]
    fn finds_a_line_of_letters() {
        let picture = line_of("ABC", 6, 10);
        let parts = components(&ink_mask(&picture), picture.width, picture.height);
        assert_eq!(parts.len(), 3);
        let lines = text_lines(&parts, &picture);
        assert_eq!(lines.len(), 1);
        let mut xs: Vec<i32> = parts.iter().map(|part| part.x0).collect();
        xs.sort();
        assert_eq!(lines[0].iter().map(|part| part.x0).collect::<Vec<_>>(), xs);
    }

    #[test]
    fn learn_pairs_letters_and_refuses_a_wrong_count() {
        let picture = line_of("AB", 6, 10);
        let (known, tallest) = learn(&picture, "AB").expect("learn");
        assert_eq!(known.keys().copied().collect::<Vec<_>>(), vec!['A', 'B']);
        assert!(tallest > 30);
        assert!(learn(&picture, "ABC").is_err());
    }

    #[test]
    fn the_same_shape_has_a_small_distance() {
        let picture = line_of("AB", 6, 10);
        let (mut known, _) = learn(&picture, "AB").expect("learn");
        let mut a = known.remove(&'A').expect("A");
        let copy = a.clone();
        let mut b = known.remove(&'B').expect("B");
        let mut copy = copy;
        assert!(distance(&mut a, &mut copy) < 0.01);
        assert!(distance(&mut a, &mut b) > 0.05);
    }
}
