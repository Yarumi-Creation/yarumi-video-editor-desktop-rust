//! Playing sound faster or slower at its own pitch (WSOLA): short pieces of it are laid over each other at the new
//! pace, each moved a little to where its wave fits the one before.

/// The two pieces that overlap now: the number of the first, and where in the source each has its middle.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pieces {
    k: i64,
    a: i64,
    b: i64,
}

/// `n` stereo frames from `from` on, both counted from the start of the segment. `read` gives source frames, counted
/// along the direction of play, silent where there are none.
pub(crate) fn stretch<E>(
    mut read: impl FnMut(i64, usize) -> Result<Vec<f32>, E>,
    state: &mut Option<Pieces>,
    speed: f64,
    (from, n): (i64, usize),
    rate: u32,
) -> Result<Vec<f32>, E> {
    // 25 ms between pieces; each may move half that way, a whole wave of 80 Hz in all.
    let hop = rate as i64 / 40;
    let slack = hop / 2;
    let middle = |k: i64| (k as f64 * hop as f64 * speed).round() as i64;
    let mut out = Vec::with_capacity(n * 2);
    let (mut t, end) = (from, from + n as i64);
    while t < end {
        let k = t.div_euclid(hop);
        let lo = middle(k).min(middle(k + 1) - hop) - slack;
        let hi = (middle(k) + hop).max(middle(k + 1)) + slack + 1;
        let src = read(lo, (hi - lo) as usize)?;
        let at = |i: i64| (i - lo) as usize;
        let p = match *state {
            Some(p) if p.k == k => p,
            old => {
                let a = old.filter(|p| p.k + 1 == k).map_or(middle(k), |p| p.b);
                let fit = best_fit(
                    &src,
                    at(a),
                    at(middle(k + 1) - hop - slack),
                    2 * slack as usize,
                    hop as usize,
                );
                let b = middle(k + 1) - slack + fit as i64;
                Pieces { k, a, b }
            }
        };
        *state = Some(p);
        let stop = end.min((k + 1) * hop);
        for t in t..stop {
            let i = t - k * hop;
            let w = i as f32 / hop as f32;
            let (x, y) = (at(p.a + i) * 2, at(p.b - hop + i) * 2);
            for ch in 0..2 {
                out.push(src[x + ch] * (1.0 - w) + src[y + ch] * w);
            }
        }
        t = stop;
    }
    Ok(out)
}

/// How far from `from` (at most `range`) the `len` frames are most like those at `like`.
fn best_fit(src: &[f32], like: usize, from: usize, range: usize, len: usize) -> usize {
    let mono: Vec<f32> = src.as_chunks::<2>().0.iter().map(|f| f[0] + f[1]).collect();
    let score = |d: usize, step: usize| {
        let (mut dot, mut power) = (0.0f32, 1e-9f32);
        for i in (0..len).step_by(step) {
            let v = mono[from + d + i];
            dot += v * mono[like + i];
            power += v * v;
        }
        dot / power.sqrt()
    };
    let best = |c: &mut dyn Iterator<Item = usize>, step| {
        c.map(|d| (score(d, step), d))
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map_or(range / 2, |x| x.1)
    };
    let near = best(&mut (0..=range).step_by(4), 4);
    best(&mut (near.saturating_sub(3)..=(near + 3).min(range)), 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    /// A second of a 200 Hz tone at another speed, made in blocks of 512.
    fn played(speed: f64) -> Vec<f32> {
        let tone = |i: i64| (std::f32::consts::TAU * 200.0 * i as f32 / RATE as f32).sin() * 0.5;
        let read = |lo: i64, n: usize| Ok::<_, ()>((lo..lo + n as i64).flat_map(|i| [tone(i); 2]).collect());
        let mut state = None;
        (0..94)
            .flat_map(|b| stretch(read, &mut state, speed, (b * 512, 512), RATE).unwrap())
            .step_by(2)
            .collect()
    }

    #[test]
    fn a_tone_keeps_its_pitch_and_level_at_any_speed() {
        for speed in [0.25, 0.5, 0.9, 1.25, 2.0, 4.0] {
            let out = played(speed);
            assert_eq!(out.len(), 94 * 512);
            let rising = out.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
            assert!((199..=203).contains(&rising), "{speed}: {rising} Hz");
            // Every wave as loud as the source: the pieces fit.
            let quiet = out[2400..]
                .as_chunks::<240>()
                .0
                .iter()
                .map(|w| w.iter().fold(0f32, |m, v| m.max(v.abs())))
                .fold(1f32, f32::min);
            assert!(quiet > 0.47, "{speed}: {quiet}");
            let jump = out.windows(2).fold(0f32, |m, w| m.max((w[1] - w[0]).abs()));
            assert!(jump < 0.02, "{speed}: {jump}");
        }
    }
}
