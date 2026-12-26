//! Numbered pictures (`shot_0001.exr`, `shot_0002.exr`, …) read as one video. They are named by a path that says
//! which pictures belong to it and how fast they follow each other: `shot_[0001-0120@24].exr`.

use crate::{Result, ff};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use yarumi_core::FrameRate;

#[derive(Debug, Clone, PartialEq)]
pub struct Numbered {
    pub dir: PathBuf,
    pub prefix: String,
    pub first: u32,
    pub last: u32,
    /// Fewest digits of a number.
    pub digits: usize,
    /// With its dot.
    pub extension: String,
    pub rate: FrameRate,
}

impl Numbered {
    /// Reads a path written by `path`; `None` for any other.
    pub fn parse(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?;
        let (rest, extension) = name.rsplit_once('.')?;
        let (prefix, range) = rest.strip_suffix(']')?.rsplit_once('[')?;
        let (numbers, rate) = range.split_once('@')?;
        let (first, last) = numbers.split_once('-')?;
        let number = |t: &str| t.bytes().all(|b| b.is_ascii_digit()).then(|| t.parse::<u32>().ok())?;
        let n = Self {
            dir: path.parent()?.to_path_buf(),
            prefix: prefix.into(),
            first: number(first)?,
            last: number(last)?,
            digits: first.len(),
            extension: format!(".{extension}"),
            rate: rate_of(rate.parse().ok()?)?,
        };
        (n.last > n.first && n.last - n.first < 1_000_000 && n.digits < 10).then_some(n)
    }

    /// The unbroken run of numbered pictures `picked` belongs to; `None` when it stands alone.
    pub fn find(picked: &Path, rate: FrameRate) -> Option<Self> {
        let name = picked.file_name()?.to_str()?;
        let (stem, extension) = name.rsplit_once('.')?;
        let prefix = stem.trim_end_matches(|c: char| c.is_ascii_digit());
        let digits = stem.len() - prefix.len();
        let picked_number: u32 = stem[prefix.len()..].parse().ok()?;
        let dir = picked.parent()?;
        let names = names(dir);
        // Written with leading zeros (…, 0099, 0100) or without (…, 99, 100): whichever finds more.
        let run = |digits: usize| {
            let there = |i: u32| names.contains(&format!("{prefix}{i:0digits$}.{extension}"));
            let first = (0..picked_number).rev().take_while(|i| there(*i)).last();
            let last = (picked_number + 1..).take_while(|i| there(*i)).last();
            let first = first.unwrap_or(picked_number);
            Self {
                dir: dir.into(),
                prefix: prefix.into(),
                first,
                last: last.unwrap_or(picked_number),
                digits: format!("{first:0digits$}").len(),
                extension: format!(".{extension}"),
                rate,
            }
        };
        let best = [run(digits), run(1)].into_iter().max_by_key(|n| n.last - n.first)?;
        // Read back, so that nothing is made that could not be opened again.
        Self::parse(&best.path())
    }

    pub fn path(&self) -> PathBuf {
        let (rate, digits) = (self.rate.to_f64(), self.digits);
        let rate = format!("{rate:.3}");
        let rate = rate.trim_end_matches('0').trim_end_matches('.');
        self.dir.join(format!(
            "{}[{:0digits$}-{:0digits$}@{rate}]{}",
            self.prefix, self.first, self.last, self.extension
        ))
    }

    fn name(&self, i: u32) -> String {
        format!("{}{i:0digits$}{}", self.prefix, self.extension, digits = self.digits)
    }

    /// Its pictures, in order.
    pub fn files(&self) -> impl Iterator<Item = PathBuf> + '_ {
        (self.first..=self.last).map(|i| self.dir.join(self.name(i)))
    }

    fn complete(&self) -> bool {
        let names = names(&self.dir);
        (self.first..=self.last).all(|i| names.contains(&self.name(i)))
    }
}

fn names(dir: &Path) -> HashSet<String> {
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
    files.filter_map(|f| f.file_name().into_string().ok()).collect()
}

/// The exact rate behind three decimals: 23.976 is 24000/1001.
fn rate_of(fps: f64) -> Option<FrameRate> {
    if !(0.01..=1000.0).contains(&fps) {
        return None;
    }
    let whole = (fps * 1.001).round();
    if fps.fract() > 0.0 && (whole / 1.001 - fps).abs() < 0.001 {
        return Some(FrameRate::ntsc(whole as i64));
    }
    FrameRate::new((fps * 1000.0).round() as i64, 1000).ok()
}

/// Whether the media at `path` is there: the file, or every picture of a sequence.
pub fn present(path: &Path) -> bool {
    path.is_file() || Numbered::parse(path).is_some_and(|n| n.complete())
}

/// Opens a file or numbered pictures.
pub(crate) fn input(path: &Path) -> Result<ffmpeg_next::format::context::Input> {
    let Some(n) = Numbered::parse(path).filter(|_| !path.is_file()) else {
        return ffmpeg_next::format::input(path).map_err(ff(path));
    };
    if !n.complete() {
        // FFmpeg would skip or stop at the gap without a word.
        return Err(ff(path)(ffmpeg_next::Error::Other {
            errno: ffmpeg_next::util::error::ENOENT,
        }));
    }
    let plain = |t: &str| t.replace('%', "%%");
    let pattern = format!("{}%0{}d{}", plain(&n.prefix), n.digits, plain(&n.extension));
    let pattern = match n.dir.to_str() {
        Some(d) => Path::new(&plain(d)).join(pattern),
        None => n.dir.join(pattern),
    };
    let mut options = ffmpeg_next::Dictionary::new();
    options.set("pattern_type", "sequence");
    options.set("start_number", &n.first.to_string());
    let r = n.rate.frame_to_seconds(1);
    options.set("framerate", &format!("{}/{}", r.den(), r.num()));
    ffmpeg_next::format::input_with_dictionary(&pattern, options).map_err(ff(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_are_found_and_named() {
        let dir = std::env::temp_dir().join(format!("yarumi-numbered-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let make = |n: &str| std::fs::write(dir.join(n), b"x").unwrap();
        for i in [3, 4, 5, 6, 9] {
            make(&format!("a_{i:04}.png"));
        }
        for i in 8..=11 {
            make(&format!("b{i}.png"));
        }
        make("alone7.png");
        let film = FrameRate::ntsc(24);
        let find = |n: &str| Numbered::find(&dir.join(n), film).map(|n| n.path());
        let named = |n: &str| Some(dir.join(n));
        assert_eq!(find("a_0005.png"), named("a_[0003-0006@23.976].png"));
        assert_eq!(find("b8.png"), named("b[8-11@23.976].png"));
        assert_eq!(find("b10.png"), named("b[8-11@23.976].png"));
        assert_eq!(
            (find("alone7.png"), find("a_0009.png"), find("none.png")),
            (None, None, None)
        );

        let n = Numbered::parse(&find("b10.png").unwrap()).unwrap();
        assert_eq!(n.rate, film);
        let files: Vec<_> = n.files().collect();
        assert_eq!(
            (files.len(), &files[0], &files[3]),
            (4, &dir.join("b8.png"), &dir.join("b11.png"))
        );
        assert!(present(&n.path()));
        std::fs::remove_file(dir.join("b9.png")).unwrap();
        assert!(!present(&n.path()));
        for bad in [
            "b[8-11].png",
            "b[11-8@24].png",
            "b[8-11@0].png",
            "b[+8-11@24].png",
            "b[0-4000000@24].png",
            "b.png",
        ] {
            assert_eq!(Numbered::parse(Path::new(bad)), None, "{bad}");
        }
        for fps in [
            FrameRate::fps(24),
            FrameRate::fps(60),
            FrameRate::ntsc(30),
            FrameRate::new(25, 2).unwrap(),
        ] {
            let n = Numbered { rate: fps, ..n.clone() };
            assert_eq!(Numbered::parse(&n.path()), Some(n));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
