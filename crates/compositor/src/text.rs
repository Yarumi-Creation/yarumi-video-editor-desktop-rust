//! Title rasterizing: styled text on a transparent canvas-sized image, so titles use the same transform,
//! grade and opacity path as media frames. Fonts come from the system (fontdb), loaded once per family
//! and weight.

use ab_glyph::{Font, FontArc, FontVec, PxScale, ScaleFont, point};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use yarumi_core::Rational;
use yarumi_media::VideoFrame;
use yarumi_timeline::{TextAlign, TextStyle};

/// Gap between the frame edge and left / right aligned text, relative to the frame width.
const MARGIN: f32 = 0.05;

fn db() -> &'static fontdb::Database {
    static DB: OnceLock<fontdb::Database> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        db
    })
}

/// Installed font families, sorted and de-duplicated.
pub fn font_families() -> Vec<String> {
    let mut v: Vec<String> = db()
        .faces()
        .filter_map(|f| f.families.first().map(|(n, _)| n.clone()))
        .collect();
    v.sort_by_key(|n| n.to_lowercase());
    v.dedup();
    v
}

/// `family` when installed (else the system sans-serif), at the requested weight.
fn font(family: &str, bold: bool) -> Result<FontArc, String> {
    type Cache = HashMap<(String, bool), Result<FontArc, String>>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let mut cache = cache.lock().map_err(|_| "font cache poisoned")?;
    cache
        .entry((family.to_string(), bold))
        .or_insert_with(|| {
            let families = [fontdb::Family::Name(family), fontdb::Family::SansSerif];
            let id = db()
                .query(&fontdb::Query {
                    families: if family.is_empty() { &families[1..] } else { &families },
                    weight: if bold {
                        fontdb::Weight::BOLD
                    } else {
                        fontdb::Weight::NORMAL
                    },
                    ..Default::default()
                })
                .ok_or("no sans-serif system font found for titles")?;
            db().with_face_data(id, |data, index| FontVec::try_from_vec_and_index(data.to_vec(), index))
                .ok_or("system font could not be read")?
                .map(FontArc::new)
                .map_err(|e| format!("system font is invalid: {e}"))
        })
        .clone()
}

/// `text` split on `\n` and greedily word-wrapped to fit `max` pixels (a word wider than that stays whole).
fn wrap(text: &str, max: f32, width: impl Fn(&str) -> f32) -> Vec<String> {
    let mut out = Vec::new();
    for para in text.lines() {
        let mut line = String::new();
        for word in para.split(' ') {
            let next = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            if !line.is_empty() && width(&next) > max {
                out.push(std::mem::replace(&mut line, word.to_string()));
            } else {
                line = next;
            }
        }
        out.push(line);
    }
    out
}

/// `text` (lines split on `\n`, long lines wrapped inside the margins) in `style`, centred vertically in a
/// transparent `w`×`h` RGBA image.
pub fn rasterize(text: &str, style: &TextStyle, w: u32, h: u32) -> Result<VideoFrame, String> {
    let font = font(&style.font, style.bold)?;
    let scaled = font.as_scaled(PxScale::from(h as f32 * style.size as f32 / 100.0));
    let line_h = scaled.ascent() - scaled.descent() + scaled.line_gap();
    let measure = |s: &str| -> f32 { s.chars().map(|c| scaled.h_advance(font.glyph_id(c))).sum() };
    let lines = wrap(text, w as f32 * (1.0 - 2.0 * MARGIN), measure);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for px in rgba.as_chunks_mut::<4>().0 {
        px[..3].copy_from_slice(&style.color[..3]);
    }
    let alpha = style.color[3] as f32 / 255.0;
    let top = (h as f32 - line_h * lines.len() as f32) / 2.0;
    for (n, line) in lines.iter().enumerate() {
        let width = measure(line);
        let margin = w as f32 * MARGIN;
        let mut x = match style.align {
            TextAlign::Left => margin,
            TextAlign::Center => (w as f32 - width) / 2.0,
            TextAlign::Right => w as f32 - margin - width,
        };
        let baseline = top + line_h * n as f32 + scaled.ascent();
        let mut prev = None;
        for c in line.chars() {
            let id = font.glyph_id(c);
            if let Some(p) = prev {
                x += scaled.kern(p, id);
            }
            let glyph = id.with_scale_and_position(scaled.scale(), point(x, baseline));
            x += scaled.h_advance(id);
            prev = Some(id);
            let Some(outline) = font.outline_glyph(glyph) else {
                continue;
            };
            let b = outline.px_bounds();
            outline.draw(|gx, gy, cov| {
                let (px, py) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
                if (0..w as i32).contains(&px) && (0..h as i32).contains(&py) {
                    let a = &mut rgba[((py as u32 * w + px as u32) * 4 + 3) as usize];
                    *a = (*a).max((cov.clamp(0.0, 1.0) * alpha * 255.0).round() as u8);
                }
            });
        }
    }
    Ok(VideoFrame {
        width: w,
        height: h,
        rgba,
        time: Rational::ZERO,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn long_lines_wrap_at_spaces() {
        let w = |s: &str| s.len() as f32;
        assert_eq!(super::wrap("aa bb cc\ndd", 5.0, w), ["aa bb", "cc", "dd"]);
        assert_eq!(super::wrap("toolongword x", 5.0, w), ["toolongword", "x"]);
        assert!(super::wrap("", 5.0, w).is_empty());
    }

    #[test]
    fn text_is_centred_and_transparent_elsewhere() {
        let f = match super::rasterize("Hi\nthere", &Default::default(), 200, 100) {
            Ok(f) => f,
            Err(e) => return eprintln!("SKIPPED: {e}"),
        };
        let alpha = |x: u32, y: u32| f.rgba[((y * 200 + x) * 4 + 3) as usize];
        let covered: Vec<(u32, u32)> = (0..100)
            .flat_map(|y| (0..200).map(move |x| (x, y)))
            .filter(|&(x, y)| alpha(x, y) > 128)
            .collect();
        assert!(!covered.is_empty());
        let (min_x, max_x) = (
            covered.iter().map(|p| p.0).min().unwrap(),
            covered.iter().map(|p| p.0).max().unwrap(),
        );
        let (min_y, max_y) = (
            covered.iter().map(|p| p.1).min().unwrap(),
            covered.iter().map(|p| p.1).max().unwrap(),
        );
        assert!(min_x > 60 && max_x < 140, "centred horizontally: {min_x}..{max_x}");
        assert!(
            min_y > 25 && max_y < 75,
            "two lines centred vertically: {min_y}..{max_y}"
        );
        assert_eq!(alpha(0, 0), 0);
    }

    #[test]
    fn style_sets_colour_alignment_and_size() {
        use yarumi_timeline::{TextAlign, TextStyle};
        let style = TextStyle {
            color: [255, 0, 0, 128],
            align: TextAlign::Left,
            size: 20.0,
            ..Default::default()
        };
        let f = match super::rasterize("Hi", &style, 200, 100) {
            Ok(f) => f,
            Err(e) => return eprintln!("SKIPPED: {e}"),
        };
        let covered: Vec<u32> = (0..100u32)
            .flat_map(|y| (0..200u32).map(move |x| (x, y)))
            .filter(|&(x, y)| f.rgba[((y * 200 + x) * 4 + 3) as usize] > 100)
            .map(|(x, _)| x)
            .collect();
        assert!(!covered.is_empty());
        // Left aligned at the 5 % margin; half-transparent red.
        assert!(
            (9..30).contains(covered.iter().min().unwrap()),
            "{:?}",
            covered.iter().min()
        );
        let max_a = f.rgba.as_chunks::<4>().0.iter().map(|p| p[3]).max().unwrap();
        assert!((120..=128).contains(&max_a), "alpha {max_a}");
        assert_eq!(&f.rgba[..3], &[255, 0, 0]);
    }

    #[test]
    fn lists_installed_families() {
        let families = super::font_families();
        let mut sorted = families.clone();
        sorted.sort_by_key(|n| n.to_lowercase());
        assert_eq!(families, sorted);
    }
}
