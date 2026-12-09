//! HDR output from the 8-bit SDR picture: the composited frame is placed in a BT.2020 PQ or HLG signal at
//! the BT.2408 reference white (203 cd/m², 75 % HLG) and written as 10-bit 4:2:0. The picture itself stays
//! SDR: highlights brighter than SDR white do not exist in the 8-bit pipeline, so HDR sources lose them.

use ffmpeg_next::format::Pixel;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hdr {
    /// SMPTE ST 2084 (HDR10 signalling, no static metadata).
    Pq,
    /// ARIB STD-B67 hybrid log-gamma.
    Hlg,
}

impl Hdr {
    pub fn label(self) -> &'static str {
        match self {
            Hdr::Pq => "HDR10 (PQ)",
            Hdr::Hlg => "HLG",
        }
    }
}

/// 10-bit 4:2:0 layouts we can fill: planar little-endian (software encoders) and P010 (GPU encoders).
const FORMATS: [Pixel; 2] = [Pixel::YUV420P10LE, Pixel::P010LE];

/// The 10-bit format `codec` takes, if any.
pub fn format_for(codec: ffmpeg_next::Codec) -> Option<Pixel> {
    let list: Vec<Pixel> = codec.video().ok()?.formats()?.collect();
    FORMATS.into_iter().find(|p| list.contains(p))
}

/// Whether the encoder named `name` is in the linked FFmpeg and takes a 10-bit format we can fill.
pub fn supports(name: &str) -> bool {
    ffmpeg_next::encoder::find_by_name(name).and_then(format_for).is_some()
}

const LUT: usize = 4096;

/// Builds 10-bit BT.2020 Y'CbCr frames from 8-bit RGBA.
pub(crate) struct Converter {
    /// BT.1886 (gamma 2.4) decode of each 8-bit code to linear light, SDR white = 1.
    linear: [f32; 256],
    /// Transfer function over linear light 0..=1 (SDR white), `LUT + 1` samples.
    encode: Vec<f32>,
}

const BT709_TO_BT2020: [[f32; 3]; 3] = [
    [0.627_404, 0.329_283, 0.043_313],
    [0.069_097, 0.919_540, 0.011_362],
    [0.016_391, 0.088_013, 0.895_595],
];

fn pq(nits: f64) -> f64 {
    let (m1, m2) = (2610.0 / 16384.0, 2523.0 / 4096.0 * 128.0);
    let (c1, c2, c3) = (3424.0 / 4096.0, 2413.0 / 4096.0 * 32.0, 2392.0 / 4096.0 * 32.0);
    let l = (nits / 10_000.0).clamp(0.0, 1.0).powf(m1);
    ((c1 + c2 * l) / (1.0 + c3 * l)).powf(m2)
}

fn hlg(e: f64) -> f64 {
    let (a, b, c) = (0.178_832_77, 0.284_668_92, 0.559_910_73);
    if e <= 1.0 / 12.0 {
        (3.0 * e).sqrt()
    } else {
        a * (12.0 * e - b).ln() + c
    }
}

impl Converter {
    pub(crate) fn new(hdr: Hdr) -> Self {
        let linear = std::array::from_fn(|i| (i as f32 / 255.0).powf(2.4));
        // HLG: scene light that encodes to 75 % (BT.2408 reference white). shortcut: scales scene light
        // without the inverse OOTF, so mid-greys sit slightly off a display-referred conversion.
        let hlg_white = (((0.75 - 0.559_910_73) / 0.178_832_77f64).exp() + 0.284_668_92) / 12.0;
        let encode = (0..=LUT)
            .map(|i| {
                let l = i as f64 / LUT as f64;
                (match hdr {
                    Hdr::Pq => pq(l * 203.0),
                    Hdr::Hlg => hlg(l * hlg_white),
                }) as f32
            })
            .collect();
        Self { linear, encode }
    }

    fn transfer(&self, l: f32) -> f32 {
        let x = l.clamp(0.0, 1.0) * LUT as f32;
        let i = (x as usize).min(LUT - 1);
        let t = x - i as f32;
        self.encode[i] + (self.encode[i + 1] - self.encode[i]) * t
    }

    /// Non-linear BT.2020 R'G'B' of an sRGB/BT.709 pixel.
    fn rgb(&self, p: &[u8]) -> [f32; 3] {
        let lin = [
            self.linear[p[0] as usize],
            self.linear[p[1] as usize],
            self.linear[p[2] as usize],
        ];
        BT709_TO_BT2020.map(|m| self.transfer(m[0] * lin[0] + m[1] * lin[1] + m[2] * lin[2]))
    }

    /// Limited-range 10-bit planes (Y full size, Cb and Cr at half size each way) of a `w`×`h` RGBA image
    /// (`w`, `h` even).
    pub(crate) fn planes(&self, rgba: &[u8], w: usize, h: usize) -> [Vec<u16>; 3] {
        let mut y = vec![0u16; w * h];
        let (cw, ch) = (w / 2, h / 2);
        let (mut cb, mut cr) = (vec![0u16; cw * ch], vec![0u16; cw * ch]);
        let code = |v: f32, lo: f32, range: f32| (lo + range * v).round().clamp(0.0, 1023.0) as u16;
        for cy in 0..ch {
            for cx in 0..cw {
                let (mut sb, mut sr) = (0.0, 0.0);
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (px, py) = (cx * 2 + dx, cy * 2 + dy);
                    let i = py * w + px;
                    let [r, g, b] = self.rgb(&rgba[i * 4..i * 4 + 3]);
                    let luma = 0.2627 * r + 0.6780 * g + 0.0593 * b;
                    y[i] = code(luma, 64.0, 876.0);
                    sb += (b - luma) / 1.8814;
                    sr += (r - luma) / 1.4746;
                }
                cb[cy * cw + cx] = code(sb / 4.0, 512.0, 896.0);
                cr[cy * cw + cx] = code(sr / 4.0, 512.0, 896.0);
            }
        }
        [y, cb, cr]
    }

    /// Fills a YUV420P10LE or P010LE frame of the same size.
    pub(crate) fn fill(&self, rgba: &[u8], frame: &mut ffmpeg_next::frame::Video) {
        let (w, h) = (frame.width() as usize, frame.height() as usize);
        let [y, cb, cr] = self.planes(rgba, w, h);
        let put = |frame: &mut ffmpeg_next::frame::Video, plane: usize, rows: usize, row: &dyn Fn(usize, &mut [u8])| {
            let stride = frame.stride(plane);
            let data = frame.data_mut(plane);
            for r in 0..rows {
                row(r, &mut data[r * stride..]);
            }
        };
        let le = |dst: &mut [u8], vals: &[u16], shift: u32| {
            for (d, v) in dst.as_chunks_mut::<2>().0.iter_mut().zip(vals) {
                *d = (v << shift).to_le_bytes();
            }
        };
        let cw = w / 2;
        if frame.format() == Pixel::P010LE {
            // 10 bits in the high bits; one plane of interleaved Cb, Cr.
            put(frame, 0, h, &|r, d| le(d, &y[r * w..(r + 1) * w], 6));
            put(frame, 1, h / 2, &|r, d| {
                let uv: Vec<u16> = (0..cw).flat_map(|x| [cb[r * cw + x], cr[r * cw + x]]).collect();
                le(d, &uv, 6);
            });
        } else {
            put(frame, 0, h, &|r, d| le(d, &y[r * w..(r + 1) * w], 0));
            put(frame, 1, h / 2, &|r, d| le(d, &cb[r * cw..(r + 1) * cw], 0));
            put(frame, 2, h / 2, &|r, d| le(d, &cr[r * cw..(r + 1) * cw], 0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yuv(hdr: Hdr, rgb: [u8; 3]) -> [u16; 3] {
        let px: Vec<u8> = (0..4).flat_map(|_| [rgb[0], rgb[1], rgb[2], 255]).collect();
        let [y, cb, cr] = Converter::new(hdr).planes(&px, 2, 2);
        [y[0], cb[0], cr[0]]
    }

    #[test]
    fn reference_white_and_black_land_on_bt2408_levels() {
        // PQ 203 cd/m² is 58 % signal: 64 + 876 × 0.5807 ≈ 573; HLG reference white is 75 %: 64 + 657 = 721.
        let [y, cb, cr] = yuv(Hdr::Pq, [255, 255, 255]);
        assert!((570..=578).contains(&y), "PQ white {y}");
        assert_eq!((cb, cr), (512, 512), "white stays neutral");
        let [y, ..] = yuv(Hdr::Hlg, [255, 255, 255]);
        assert!((720..=722).contains(&y), "HLG white {y}");
        assert_eq!(yuv(Hdr::Pq, [0, 0, 0]), [64, 512, 512]);
        // Pure 709 red stays inside BT.2020 and reads as red: Cr well above neutral, Cb below.
        let [_, cb, cr] = yuv(Hdr::Pq, [255, 0, 0]);
        assert!(cr > 600 && cb < 512, "red {cb} {cr}");
        assert!((pq(10_000.0) - 1.0).abs() < 1e-9 && pq(0.0) < 1e-6);
    }
}
