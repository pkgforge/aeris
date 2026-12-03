//! Reading the XPM icons some desktop themes publish.
//!
//! Smudge's image loader handles raster formats and SVG, but not XPM. A
//! theme that only ships XPM would otherwise leave those entries without an
//! icon, so this reads the small text format directly.

use std::collections::HashMap;

use smudge::core::image::Image;

/// Reads an XPM file into an image, or reports why it could not.
pub fn load(path: &str) -> Option<Image> {
    let text = std::fs::read_to_string(path).ok()?;
    parse(&text)
}

/// Parses the quoted strings of an XPM document into an image.
pub fn parse(text: &str) -> Option<Image> {
    let strings = quoted_strings(text);
    let header = strings.first()?.split_whitespace().collect::<Vec<_>>();
    if header.len() < 4 {
        return None;
    }
    let width = header[0].parse::<usize>().ok()?;
    let height = header[1].parse::<usize>().ok()?;
    let colors = header[2].parse::<usize>().ok()?;
    let chars = header[3].parse::<usize>().ok()?;
    if width == 0 || height == 0 || chars == 0 {
        return None;
    }

    let mut palette: HashMap<&str, [u8; 4]> = HashMap::with_capacity(colors);
    for line in strings.iter().skip(1).take(colors) {
        if line.len() <= chars {
            continue;
        }
        let key = &line[..chars];
        let color = color_of(line[chars..].trim());
        palette.insert(key, color);
    }

    let mut pixels = Vec::with_capacity(width * height * 4);
    for row in strings.iter().skip(1 + colors).take(height) {
        if row.len() < width * chars {
            return None;
        }
        for at in 0..width {
            let key = &row[at * chars..(at + 1) * chars];
            pixels.extend_from_slice(palette.get(key).unwrap_or(&[0, 0, 0, 0]));
        }
    }

    Image::from_straight_rgba(width as u32, height as u32, pixels).ok()
}

/// Reads the quoted strings of an XPM document in order.
fn quoted_strings(text: &str) -> Vec<&str> {
    let mut strings = Vec::new();
    for line in text.lines() {
        let mut rest = line;
        while let Some(start) = rest.find('"') {
            let after = &rest[start + 1..];
            let Some(end) = after.find('"') else {
                break;
            };
            strings.push(&after[..end]);
            rest = &after[end + 1..];
        }
    }
    strings
}

/// Turns the colour part of one XPM colour line into RGBA.
fn color_of(definition: &str) -> [u8; 4] {
    let words = definition.split_whitespace().collect::<Vec<_>>();
    let value = words
        .iter()
        .position(|word| *word == "c")
        .and_then(|at| words.get(at + 1))
        .copied()
        .or_else(|| words.last().copied())
        .unwrap_or("None");
    parse_color(value)
}

/// Parses a hexadecimal or named colour.
fn parse_color(value: &str) -> [u8; 4] {
    if value.eq_ignore_ascii_case("none") {
        return [0, 0, 0, 0];
    }
    if let Some(hex) = value.strip_prefix('#') {
        return parse_hex(hex).unwrap_or([0, 0, 0, 255]);
    }
    named(value).unwrap_or([0, 0, 0, 255])
}

/// Parses `#RGB`, `#RRGGBB` and `#RRGGBBAA`.
fn parse_hex(hex: &str) -> Option<[u8; 4]> {
    let channel = |text: &str| u8::from_str_radix(text, 16).ok();
    match hex.len() {
        3 => {
            let mut channels = [0u8; 4];
            for (at, character) in hex.chars().enumerate() {
                let value = character.to_digit(16)? as u8 * 17;
                channels[at] = value;
            }
            channels[3] = 255;
            Some(channels)
        }
        6 | 8 => {
            let mut channels = [0u8; 4];
            for (at, byte) in hex.as_bytes().chunks(2).enumerate() {
                channels[at] = channel(std::str::from_utf8(byte).ok()?)?;
            }
            if hex.len() == 6 {
                channels[3] = 255;
            }
            Some(channels)
        }
        _ => None,
    }
}

/// The named colours XPM files commonly use.
fn named(value: &str) -> Option<[u8; 4]> {
    let value = value.to_ascii_lowercase();
    if let Some(number) = value
        .strip_prefix("gray")
        .or_else(|| value.strip_prefix("grey"))
        .and_then(|number| number.parse::<u8>().ok())
    {
        return Some([number, number, number, 255]);
    }
    Some(match value.as_str() {
        "black" => [0, 0, 0, 255],
        "white" => [255, 255, 255, 255],
        "red" => [255, 0, 0, 255],
        "green" => [0, 128, 0, 255],
        "blue" => [0, 0, 255, 255],
        "yellow" => [255, 255, 0, 255],
        "cyan" => [0, 255, 255, 255],
        "magenta" => [255, 0, 255, 255],
        "orange" => [255, 165, 0, 255],
        "purple" => [128, 0, 128, 255],
        "brown" => [165, 42, 42, 255],
        "pink" => [255, 192, 203, 255],
        "transparent" => [0, 0, 0, 0],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::parse;

    /// A two by one image with one transparent and one opaque pixel.
    #[test]
    fn reads_colours_and_pixels() {
        let document = r#"
/* XPM */
static char * sample[] = {
"2 1 2 1",
"  c None",
"X c #FF0000",
" X",
};
"#;
        let image = parse(document).expect("valid xpm");
        assert_eq!(image.width(), 2);
        assert_eq!(image.height(), 1);
        assert_eq!(image.pixels(), &[0, 0, 0, 0, 255, 0, 0, 255]);
    }

    /// A named colour is understood.
    #[test]
    fn reads_named_colours() {
        let document = r#""1 1 1 1" "X c white" "X""#;
        let image = parse(document).expect("valid xpm");
        assert_eq!(image.pixels(), &[255, 255, 255, 255]);
    }
}
