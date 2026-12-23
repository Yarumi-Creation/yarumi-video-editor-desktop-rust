//! EBU R128 loudness and true peak of a stereo mix, measured by FFmpeg's `ebur128` filter.

use ffmpeg_next::{ChannelLayout, filter, format, frame};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loudness {
    /// Integrated loudness in LUFS.
    pub lufs: f64,
    /// Highest true (between-sample) peak in dBTP.
    pub peak_db: f64,
}

/// Takes interleaved stereo in order and reports the loudness of everything it was given.
pub struct LoudnessMeter {
    graph: filter::Graph,
    rate: u32,
    pos: i64,
    lufs: f64,
    peak: f64,
}

fn err(stage: &'static str) -> impl Fn(ffmpeg_next::Error) -> String {
    move |e| format!("loudness {stage}: {e}")
}

impl LoudnessMeter {
    pub fn new(rate: u32) -> Result<Self, String> {
        crate::init();
        let mut g = filter::Graph::new();
        let args = format!("sample_rate={rate}:sample_fmt=flt:channel_layout=stereo:time_base=1/{rate}");
        g.add(&filter::find("abuffer").ok_or("no abuffer filter")?, "in", &args)
            .map_err(err("source"))?;
        g.add(&filter::find("abuffersink").ok_or("no abuffersink filter")?, "out", "")
            .map_err(err("sink"))?;
        g.output("in", 0)
            .and_then(|p| p.input("out", 0))
            .and_then(|p| p.parse("ebur128=metadata=1:peak=true:framelog=quiet"))
            .map_err(err("filter"))?;
        g.validate().map_err(err("graph"))?;
        Ok(Self {
            graph: g,
            rate,
            pos: 0,
            lufs: f64::NEG_INFINITY,
            peak: 0.0,
        })
    }

    pub fn push(&mut self, stereo: &[f32]) -> Result<(), String> {
        let n = stereo.len() / 2;
        if n == 0 {
            return Ok(());
        }
        let packed = format::Sample::F32(format::sample::Type::Packed);
        let mut f = frame::Audio::new(packed, n, ChannelLayout::STEREO);
        f.set_rate(self.rate);
        f.set_pts(Some(self.pos));
        for (d, s) in f.data_mut(0).as_chunks_mut::<4>().0.iter_mut().zip(stereo) {
            *d = s.to_ne_bytes();
        }
        self.pos += n as i64;
        let mut source = self.graph.get("in").ok_or("no source")?;
        source.source().add(&f).map_err(err("input"))?;
        self.read()
    }

    fn read(&mut self) -> Result<(), String> {
        let mut out = frame::Audio::empty();
        let mut sink = self.graph.get("out").ok_or("no sink")?;
        while sink.sink().frame(&mut out).is_ok() {
            let meta = out.metadata();
            let get = |k: &str| meta.get(k).and_then(|v| v.parse::<f64>().ok());
            if let Some(v) = get("lavfi.r128.I") {
                self.lufs = v;
            }
            for k in ["lavfi.r128.true_peaks_ch0", "lavfi.r128.true_peaks_ch1"] {
                // Reported with three decimals: round up, so a peak is never understated.
                if let Some(v) = get(k).filter(|v| *v > 0.0) {
                    self.peak = self.peak.max(v + 0.0005);
                }
            }
        }
        Ok(())
    }

    /// `None` when the sound is silent or shorter than the 0.4 s that loudness is defined over.
    pub fn finish(mut self) -> Result<Option<Loudness>, String> {
        // The filter reports every tenth of a second: fill the last one up so it counts.
        let block = self.rate as i64 / 10;
        let missing = (block - self.pos % block) % block;
        self.push(&vec![0.0; missing as usize * 2])?;
        Ok((self.lufs > -70.0 && self.peak > 0.0).then(|| Loudness {
            lufs: self.lufs,
            peak_db: 20.0 * self.peak.log10(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(amp: f32, seconds: f32) -> Option<Loudness> {
        let mut m = LoudnessMeter::new(48_000).unwrap();
        let s: Vec<f32> = (0..(48_000.0 * seconds) as usize)
            .flat_map(|i| [amp * (i as f32 * 997.0 * std::f32::consts::TAU / 48_000.0).sin(); 2])
            .collect();
        for c in s.chunks(1918) {
            m.push(c).unwrap();
        }
        m.finish().unwrap()
    }

    #[test]
    fn measures_the_ebu_reference_tone() {
        // EBU Tech 3341: a stereo 1 kHz sine at -23 dBFS reads -23 LUFS.
        let l = sine(10f32.powf(-23.0 / 20.0), 3.0).unwrap();
        assert!((l.lufs + 23.0).abs() < 0.15 && (l.peak_db + 23.0).abs() < 0.15, "{l:?}");
        assert_eq!(sine(0.0, 1.0), None, "silence");
        assert_eq!(sine(0.5, 0.2), None, "too short");
    }
}
