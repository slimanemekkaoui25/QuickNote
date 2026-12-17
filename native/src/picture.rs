//! Pages of documents as pictures: scans, photos and what the server draws of a PDF. Read, put
//! upright and shrunk before the window sees them: a photo of a phone takes 48 MB as it is.

use cpui::Bitmap;

/// Reads a PNG, JPEG or WebP picture, upright, at most `width` dots wide. `turned` is how far the
/// page had to be turned on top of that to be read, in degrees to the right. `None` if it is none
/// of them, or damaged.
pub fn open(bytes: &[u8], turned: i32, width: u32) -> Option<Bitmap> {
    let (bitmap, upright) = match bytes {
        [0x89, b'P', b'N', b'G', ..] => (Bitmap::from_png(bytes).ok()?, 1),
        [0xff, 0xd8, ..] => (Bitmap::from_jpeg(bytes).ok()?, orientation(bytes).unwrap_or(1)),
        [b'R', b'I', b'F', b'F', ..] => (Bitmap::from_webp(bytes).ok()?, 1),
        _ => return None,
    };
    let turns = [upright, undo(turned)];
    let aside = turns.iter().filter(|way| **way >= 5).count() == 1;
    let size = bitmap.size();
    let (across, along) = if aside { (size.1, size.0) } else { size };
    let wide = width.clamp(1, across.max(1));
    let tall = ((along as f32 * wide as f32 / across as f32).round() as u32).clamp(1, along.max(1));
    let small = if aside { (tall, wide) } else { (wide, tall) };
    let mut rgba = match small == size {
        true => bitmap.rgba().to_vec(),
        false => cpui_render::scale_rgba(bitmap.rgba(), size.0, (0, 0, size.0, size.1), small),
    };
    drop(bitmap);
    // On paper: the ink of a transparent picture would be lost on the sea.
    for pixel in rgba.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        if alpha < 255 {
            for part in &mut pixel[..3] {
                *part = ((u32::from(*part) * alpha + 255 * (255 - alpha)) / 255) as u8;
            }
            pixel[3] = 255;
        }
    }
    let mut size = small;
    for way in turns {
        (rgba, size) = turn(rgba, size, way);
    }
    Bitmap::from_rgba(size.0, size.1, rgba)
}

/// A part of a picture, given in shares of its sides, grown or shrunk to `width` dots.
pub fn part(of: &Bitmap, (x, y, w, h): (f32, f32, f32, f32), width: u32) -> Option<Bitmap> {
    let (across, along) = of.size();
    let left = ((x * across as f32) as u32).min(across.checked_sub(1)?);
    let top = ((y * along as f32) as u32).min(along.checked_sub(1)?);
    let wide = ((w * across as f32).ceil() as u32).clamp(1, across - left);
    let tall = ((h * along as f32).ceil() as u32).clamp(1, along - top);
    let height = (tall as f32 * width as f32 / wide as f32).round().max(1.0) as u32;
    if width <= wide {
        let rgba = cpui_render::scale_rgba(of.rgba(), across, (left, top, wide, tall), (width, height));
        return Bitmap::from_rgba(width, height, rgba);
    }
    // Between the dots, as a lens would: grown dot for dot, letters turn into stairs.
    let pixel = |column: u32, row: u32| {
        let at = ((top + row.min(tall - 1)) * across + left + column.min(wide - 1)) as usize * 4;
        &of.rgba()[at..at + 4]
    };
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for row in 0..height {
        let v = ((row as f32 + 0.5) * tall as f32 / height as f32 - 0.5).max(0.0);
        for column in 0..width {
            let u = ((column as f32 + 0.5) * wide as f32 / width as f32 - 0.5).max(0.0);
            let (c, r, across, down) = (u as u32, v as u32, u.fract(), v.fract());
            let corners = [pixel(c, r), pixel(c + 1, r), pixel(c, r + 1), pixel(c + 1, r + 1)];
            for i in 0..4 {
                let [a, b, c, d] = corners.map(|corner| f32::from(corner[i]));
                let (above, under) = (a + (b - a) * across, c + (d - c) * across);
                rgba.push((above + (under - above) * down).round() as u8);
            }
        }
    }
    Bitmap::from_rgba(width, height, rgba)
}

/// What puts a page back after it was turned to the right, as a camera says it.
fn undo(turned: i32) -> u16 {
    match turned.rem_euclid(360) {
        45..135 => 8,
        135..225 => 3,
        225..315 => 6,
        _ => 1,
    }
}

/// How the camera was held, from 1 to 8, as a JPEG file may say it. Browsers follow it, and so does
/// what reads the text: the places of the words only fit the picture put upright.
fn orientation(jpeg: &[u8]) -> Option<u16> {
    let mut at = 2;
    loop {
        let [0xff, kind, high, low] = *jpeg.get(at..at + 4)? else { return None };
        // The picture itself begins: there is nothing to read any more.
        if kind == 0xda {
            return None;
        }
        let length = usize::from(u16::from_be_bytes([high, low]));
        let body = jpeg.get(at + 4..at + 2 + length)?;
        if let (0xe1, Some(tiff)) = (kind, body.strip_prefix(b"Exif\0\0")) {
            return held(tiff);
        }
        at += 2 + length;
    }
}

fn held(tiff: &[u8]) -> Option<u16> {
    let little = tiff.starts_with(b"II");
    let short = |at: usize| {
        let pair: [u8; 2] = tiff.get(at..at + 2)?.try_into().ok()?;
        Some(if little { u16::from_le_bytes(pair) } else { u16::from_be_bytes(pair) })
    };
    let long = |at: usize| {
        let four: [u8; 4] = tiff.get(at..at + 4)?.try_into().ok()?;
        Some(if little { u32::from_le_bytes(four) } else { u32::from_be_bytes(four) } as usize)
    };
    let first = long(4)?;
    let entries = usize::from(short(first)?);
    let entry = (0..entries).map(|i| first + 2 + i * 12).find(|at| short(*at) == Some(0x0112))?;
    short(entry + 8).filter(|way| (1..=8).contains(way))
}

/// Puts a picture upright from the way it was held.
fn turn(rgba: Vec<u8>, (w, h): (u32, u32), way: u16) -> (Vec<u8>, (u32, u32)) {
    if !(2..=8).contains(&way) {
        return (rgba, (w, h));
    }
    let size = if way >= 5 { (h, w) } else { (w, h) };
    let mut out = Vec::with_capacity(rgba.len());
    for y in 0..size.1 {
        for x in 0..size.0 {
            let (column, row) = match way {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (y, h - 1 - x),
                7 => (w - 1 - y, h - 1 - x),
                _ => (w - 1 - y, x),
            };
            let at = (row * w + column) as usize * 4;
            out.extend_from_slice(&rgba[at..at + 4]);
        }
    }
    (out, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three dots over three others, each of its own shade.
    fn dots() -> Vec<u8> {
        (1..=6u8).flat_map(|shade| [shade * 10, 0, 0, 255]).collect()
    }

    fn shades(rgba: &[u8]) -> Vec<u8> {
        rgba.as_chunks::<4>().0.iter().map(|pixel| pixel[0] / 10).collect()
    }

    #[test]
    fn a_picture_is_put_upright() {
        let upright = |way| {
            let (rgba, size) = turn(dots(), (3, 2), way);
            (shades(&rgba), size)
        };
        assert_eq!(upright(1), (vec![1, 2, 3, 4, 5, 6], (3, 2)));
        assert_eq!(upright(3), (vec![6, 5, 4, 3, 2, 1], (3, 2)));
        // Held to the left: turned a quarter to the right.
        assert_eq!(upright(6), (vec![4, 1, 5, 2, 6, 3], (2, 3)));
        assert_eq!(upright(8), (vec![3, 6, 2, 5, 1, 4], (2, 3)));
        assert_eq!(upright(2), (vec![3, 2, 1, 6, 5, 4], (3, 2)));
    }

    #[test]
    fn a_turned_page_is_turned_back() {
        let (right, size) = turn(dots(), (3, 2), 6);
        assert_eq!(turn(right, size, undo(90)).0, dots());
        assert_eq!((undo(0), undo(180), undo(-90), undo(360)), (1, 3, 6, 1));
    }

    #[test]
    fn the_camera_is_heard_in_both_orders_of_bytes() {
        let file = |tiff: &[u8]| {
            let mut out = vec![0xff, 0xd8, 0xff, 0xe0, 0, 4, 1, 2, 0xff, 0xe1];
            out.extend(((tiff.len() + 8) as u16).to_be_bytes());
            out.extend(b"Exif\0\0");
            out.extend(tiff);
            out
        };
        let big = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        let little = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x08\0\0\0\0\0\0\0";
        assert_eq!(orientation(&file(big)), Some(6));
        assert_eq!(orientation(&file(little)), Some(8));
        // Cut anywhere, it says nothing rather than something else.
        let whole = file(big);
        assert!((0..whole.len() - 8).all(|end| orientation(&whole[..end]).is_none_or(|way| way == 6)));
    }

    #[test]
    fn a_part_is_taken_where_it_is() {
        let picture = Bitmap::from_rgba(3, 2, dots()).unwrap();
        let right = part(&picture, (2.0 / 3.0, 0.5, 0.3, 0.5), 1).unwrap();
        assert_eq!(shades(right.rgba()), [6]);
        let grown = part(&picture, (0.0, 0.0, 1.0, 1.0), 30).unwrap();
        assert_eq!(grown.size(), (30, 20));
        assert_eq!((grown.rgba()[0], grown.rgba()[30 * 20 * 4 - 4]), (10, 60));
        // Beyond its edges, what is left of it.
        assert!(part(&picture, (0.99, 0.99, 5.0, 5.0), 4).is_some());
    }

    #[test]
    fn anything_else_is_no_picture() {
        for bytes in [&b""[..], b"%PDF-1.7", b"\x89PNG", b"\xff\xd8\xff", b"RIFF"] {
            assert!(open(bytes, 0, 100).is_none());
        }
    }
}
