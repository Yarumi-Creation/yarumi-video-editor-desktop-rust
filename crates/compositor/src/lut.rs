//! 3D LUTs in the Adobe/Resolve `.cube` format, applied with trilinear interpolation to 8-bit sRGB pixels
//! before the clip's grade. Files are only read, and cached by path and modification time.
// The GPU compositor runs the same trilinear lookup in effects.wgsl from a 3D texture of the entries.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq)]
pub struct Lut3d {
    pub size: usize,
    min: [f32; 3],
    max: [f32; 3],
    /// `size`³ entries, red fastest, then green, then blue.
    data: Vec<[f32; 3]>,
}

/// Parses a `.cube` file with a `LUT_3D_SIZE`.
pub fn parse_cube(text: &str) -> Result<Lut3d, String> {
    let (mut size, mut min, mut max) = (None, [0.0f32; 3], [1.0f32; 3]);
    let mut data = Vec::new();
    let three = |parts: &[&str], n: usize| -> Result<[f32; 3], String> {
        let v: Vec<f32> = parts
            .iter()
            .map(|p| {
                p.parse::<f32>()
                    .map_err(|_| format!("line {n}: \"{p}\" is not a number"))
            })
            .collect::<Result<_, _>>()?;
        <[f32; 3]>::try_from(v).map_err(|_| format!("line {n}: expected three numbers"))
    };
    for (i, line) in text.lines().enumerate() {
        let n = i + 1;
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        match parts[0] {
            "TITLE" => {}
            "LUT_1D_SIZE" => return Err("1D LUTs are not supported; use a 3D .cube LUT".into()),
            "LUT_3D_SIZE" => {
                let s: usize = parts
                    .get(1)
                    .and_then(|s| s.parse().ok())
                    .ok_or(format!("line {n}: bad LUT_3D_SIZE"))?;
                if !(2..=256).contains(&s) {
                    return Err(format!("line {n}: LUT_3D_SIZE {s} is out of range (2..256)"));
                }
                size = Some(s);
            }
            "DOMAIN_MIN" => min = three(&parts[1..], n)?,
            "DOMAIN_MAX" => max = three(&parts[1..], n)?,
            k if k.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) => {} // other keywords
            _ => data.push(three(&parts, n)?),
        }
    }
    let size = size.ok_or("not a 3D LUT: LUT_3D_SIZE is missing")?;
    if data.len() != size.pow(3) {
        return Err(format!(
            "expected {} entries for size {size}, found {}",
            size.pow(3),
            data.len()
        ));
    }
    if (0..3).any(|c| max[c] <= min[c]) {
        return Err("DOMAIN_MAX must be greater than DOMAIN_MIN".into());
    }
    Ok(Lut3d { size, min, max, data })
}

impl Lut3d {
    /// Domain min and max per channel.
    pub(crate) fn domain(&self) -> ([f32; 3], [f32; 3]) {
        (self.min, self.max)
    }

    /// Entries as RGBA f32 texels in 3D-texture order (red is x, green y, blue z).
    pub(crate) fn texels(&self) -> Vec<f32> {
        self.data.iter().flat_map(|c| [c[0], c[1], c[2], 1.0]).collect()
    }

    fn at(&self, r: usize, g: usize, b: usize) -> [f32; 3] {
        self.data[r + self.size * (g + self.size * b)]
    }

    /// Maps one 8-bit RGB pixel (alpha untouched by the caller).
    pub fn apply(&self, px: [u8; 3]) -> [u8; 3] {
        let n = (self.size - 1) as f32;
        let mut idx = [0usize; 3];
        let mut frac = [0f32; 3];
        for c in 0..3 {
            let v = px[c] as f32 / 255.0;
            let t = ((v - self.min[c]) / (self.max[c] - self.min[c])).clamp(0.0, 1.0) * n;
            idx[c] = (t.floor() as usize).min(self.size - 2);
            frac[c] = t - idx[c] as f32;
        }
        let [r, g, b] = idx;
        let [fr, fg, fb] = frac;
        let lerp = |a: [f32; 3], b: [f32; 3], t: f32| std::array::from_fn::<f32, 3, _>(|c| a[c] + (b[c] - a[c]) * t);
        let c00 = lerp(self.at(r, g, b), self.at(r + 1, g, b), fr);
        let c10 = lerp(self.at(r, g + 1, b), self.at(r + 1, g + 1, b), fr);
        let c01 = lerp(self.at(r, g, b + 1), self.at(r + 1, g, b + 1), fr);
        let c11 = lerp(self.at(r, g + 1, b + 1), self.at(r + 1, g + 1, b + 1), fr);
        let out = lerp(lerp(c00, c10, fg), lerp(c01, c11, fg), fb);
        out.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
    }
}

/// The LUT at `path`, parsed once per modification time.
pub fn load(path: &Path) -> Result<Arc<Lut3d>, String> {
    type Cache = HashMap<PathBuf, (Option<SystemTime>, Result<Arc<Lut3d>, String>)>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let name = path
        .file_name()
        .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    let modified = std::fs::metadata(path)
        .map_err(|e| format!("LUT {name}: {e}"))?
        .modified()
        .ok();
    let mut cache = CACHE
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| "LUT cache poisoned")?;
    if let Some((m, lut)) = cache.get(path)
        && *m == modified
    {
        return lut.clone();
    }
    let lut = std::fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|t| parse_cube(&t))
        .map(Arc::new)
        .map_err(|e| format!("LUT {name}: {e}"));
    cache.insert(path.to_path_buf(), (modified, lut.clone()));
    lut
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(size: usize, f: impl Fn([f32; 3]) -> [f32; 3]) -> String {
        let mut s = format!("TITLE \"t\"\n# comment\nLUT_3D_SIZE {size}\n");
        let n = (size - 1) as f32;
        for b in 0..size {
            for g in 0..size {
                for r in 0..size {
                    let o = f([r as f32 / n, g as f32 / n, b as f32 / n]);
                    s += &format!("{} {} {}\n", o[0], o[1], o[2]);
                }
            }
        }
        s
    }

    #[test]
    fn identity_lut_is_lossless_and_mapping_lut_interpolates() {
        let id = parse_cube(&cube(17, |c| c)).unwrap();
        for v in [0u8, 1, 37, 128, 200, 254, 255] {
            assert_eq!(id.apply([v, 255 - v, v / 2]), [v, 255 - v, v / 2]);
        }
        // Inverting LUT: linear in each channel, so interpolation is exact.
        let inv = parse_cube(&cube(5, |c| c.map(|v| 1.0 - v))).unwrap();
        assert_eq!(inv.apply([0, 64, 255]), [255, 191, 0]);
        // Channel swap shows the red-fastest ordering.
        let swap = parse_cube(&cube(3, |[r, g, b]| [b, g, r])).unwrap();
        assert_eq!(swap.apply([255, 0, 0]), [0, 0, 255]);
    }

    #[test]
    fn rejects_bad_files_with_reasons() {
        assert!(parse_cube("LUT_1D_SIZE 4\n").unwrap_err().contains("1D"));
        assert!(parse_cube("0 0 0\n").unwrap_err().contains("LUT_3D_SIZE"));
        assert!(parse_cube("LUT_3D_SIZE 2\n0 0 0\n").unwrap_err().contains("expected 8"));
        assert!(parse_cube("LUT_3D_SIZE 2\n0 0 x\n").unwrap_err().contains("line 2"));
    }
}
