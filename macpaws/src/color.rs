//! Hex colours, parsed once for both front ends.
//!
//! `rgba` is the only hex parser in the project: the macOS bar turns its
//! result into an `NSColor` (`util::color`), the terminal panel uses the plain
//! channels and its own ANSI escapes (`tui`). No dependencies, and these tests
//! run on every platform.

/// sRGB channels, 0–255 each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

/// `#RGB`, `#RRGGBB` or `#RRGGBBAA`, the hash optional and surrounding
/// whitespace ignored. `#RGB` is shorthand for doubled digits; `#RRGGBBAA`
/// carries its own alpha. `None` means "not a colour".
pub fn rgba(hex: &str) -> Option<Rgba> {
    let text = hex.trim().trim_start_matches('#');
    if !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    match text.len() {
        3 => {
            let digit =
                |index: usize| Some(u8::from_str_radix(&text[index..index + 1], 16).ok()? * 17);
            Some(Rgba {
                r: digit(0)?,
                g: digit(1)?,
                b: digit(2)?,
                a: 255,
            })
        }
        6 | 8 => {
            let packed = u32::from_str_radix(text, 16).ok()?;
            let (packed, a) = if text.len() == 8 {
                (packed >> 8, (packed & 0xFF) as u8)
            } else {
                (packed, 255)
            };
            Some(Rgba {
                r: ((packed >> 16) & 0xFF) as u8,
                g: ((packed >> 8) & 0xFF) as u8,
                b: (packed & 0xFF) as u8,
                a,
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(r: u8, g: u8, b: u8) -> Option<Rgba> {
        Some(Rgba { r, g, b, a: 255 })
    }

    #[test]
    fn parses_the_usual_forms() {
        assert_eq!(rgba("#0B0B10"), solid(11, 11, 16));
        assert_eq!(rgba("0b0b10"), solid(11, 11, 16));
        assert_eq!(rgba("#FFF"), solid(255, 255, 255));
        assert_eq!(rgba("  #2DD4BF "), solid(45, 212, 191));
    }

    #[test]
    fn reads_the_alpha_of_eight_digits() {
        assert_eq!(
            rgba("#FF000080"),
            Some(Rgba {
                r: 255,
                g: 0,
                b: 0,
                a: 128,
            })
        );
        assert_eq!(
            rgba("00000000"),
            Some(Rgba {
                r: 0,
                g: 0,
                b: 0,
                a: 0,
            })
        );
    }

    #[test]
    fn rejects_nonsense() {
        assert_eq!(rgba(""), None);
        assert_eq!(rgba("#"), None);
        assert_eq!(rgba("#12345"), None);
        assert_eq!(rgba("#GGGGGG"), None);
        assert_eq!(rgba("sepia"), None);
        assert_eq!(rgba("+123456"), None);
    }
}
