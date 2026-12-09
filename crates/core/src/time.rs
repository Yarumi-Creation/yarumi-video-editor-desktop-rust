use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// Exact, normalized rational number (denominator always > 0).
/// All authoritative timing goes through this type, never through floating-point seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "(i64, i64)", into = "(i64, i64)")]
pub struct Rational {
    num: i64,
    den: i64,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("rational denominator must be non-zero")]
pub struct ZeroDenominator;

fn gcd(mut a: i128, mut b: i128) -> i128 {
    a = a.abs();
    b = b.abs();
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

impl Rational {
    pub const ZERO: Rational = Rational { num: 0, den: 1 };
    pub const ONE: Rational = Rational { num: 1, den: 1 };

    pub fn new(num: i64, den: i64) -> Result<Self, ZeroDenominator> {
        if den == 0 {
            return Err(ZeroDenominator);
        }
        Ok(Self::reduce(num as i128, den as i128))
    }

    pub const fn integer(n: i64) -> Self {
        Self { num: n, den: 1 }
    }

    fn reduce(num: i128, den: i128) -> Self {
        let g = gcd(num, den).max(1);
        let (mut n, mut d) = (num / g, den / g);
        if d < 0 {
            n = -n;
            d = -d;
        }
        Self {
            num: i64::try_from(n).expect("rational numerator overflow"),
            den: i64::try_from(d).expect("rational denominator overflow"),
        }
    }

    pub fn num(self) -> i64 {
        self.num
    }
    pub fn den(self) -> i64 {
        self.den
    }

    pub fn checked_div(self, o: Rational) -> Result<Rational, ZeroDenominator> {
        if o.num == 0 {
            return Err(ZeroDenominator);
        }
        Ok(Self::reduce(
            self.num as i128 * o.den as i128,
            self.den as i128 * o.num as i128,
        ))
    }

    pub fn recip(self) -> Result<Rational, ZeroDenominator> {
        Rational::ONE.checked_div(self)
    }

    /// Floor of the value as an integer (rounds toward negative infinity).
    pub fn floor(self) -> i64 {
        self.num.div_euclid(self.den)
    }

    /// Nearest integer, ties rounded away from zero.
    pub fn round(self) -> i64 {
        let n = self.num as i128 * 2
            + if self.num >= 0 {
                self.den as i128
            } else {
                -(self.den as i128)
            };
        (n / (2 * self.den as i128)) as i64
    }

    /// Lossy conversion for display only.
    pub fn to_f64(self) -> f64 {
        self.num as f64 / self.den as f64
    }
}

impl std::ops::Mul for Rational {
    type Output = Rational;
    fn mul(self, o: Rational) -> Rational {
        Self::reduce(self.num as i128 * o.num as i128, self.den as i128 * o.den as i128)
    }
}

impl std::ops::Add for Rational {
    type Output = Rational;
    fn add(self, o: Rational) -> Rational {
        Self::reduce(
            self.num as i128 * o.den as i128 + o.num as i128 * self.den as i128,
            self.den as i128 * o.den as i128,
        )
    }
}

impl TryFrom<(i64, i64)> for Rational {
    type Error = ZeroDenominator;
    fn try_from((n, d): (i64, i64)) -> Result<Self, Self::Error> {
        Rational::new(n, d)
    }
}

impl From<Rational> for (i64, i64) {
    fn from(r: Rational) -> Self {
        (r.num, r.den)
    }
}

impl Ord for Rational {
    fn cmp(&self, o: &Self) -> Ordering {
        (self.num as i128 * o.den as i128).cmp(&(o.num as i128 * self.den as i128))
    }
}
impl PartialOrd for Rational {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

/// Frames per second as an exact rational (e.g. 30000/1001 for 29.97).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FrameRate(pub Rational);

impl FrameRate {
    pub fn new(num: i64, den: i64) -> Result<Self, ZeroDenominator> {
        let r = Rational::new(num, den)?;
        if r.num() <= 0 {
            return Err(ZeroDenominator);
        }
        Ok(Self(r))
    }
    pub const fn fps(n: i64) -> Self {
        Self(Rational::integer(n))
    }
    pub fn ntsc(base: i64) -> Self {
        Self::new(base * 1000, 1001).expect("valid ntsc rate")
    }

    /// Seconds at the start of `frame`.
    pub fn frame_to_seconds(self, frame: i64) -> Rational {
        Rational::integer(frame)
            .checked_div(self.0)
            .expect("frame rate is non-zero")
    }

    /// Frame containing time `seconds` (floor).
    pub fn seconds_to_frame(self, seconds: Rational) -> i64 {
        (seconds * self.0).floor()
    }

    /// Converts a frame index in this rate to the frame index at `other` that is displayed at the same instant.
    pub fn convert_frame(self, frame: i64, other: FrameRate) -> i64 {
        other.seconds_to_frame(self.frame_to_seconds(frame))
    }

    /// First audio sample (at `sample_rate`) belonging to `frame`; sample-accurate, no float drift.
    pub fn frame_to_sample(self, frame: i64, sample_rate: u32) -> i64 {
        (self.frame_to_seconds(frame) * Rational::integer(sample_rate as i64)).floor()
    }

    /// Nominal integer rate used for timecode (30 for 29.97).
    pub fn timecode_base(self) -> i64 {
        self.0.round()
    }

    /// 29.97 / 59.94 style rates that use drop-frame timecode.
    pub fn is_drop_frame_rate(self) -> bool {
        self.0.den() == 1001 && self.0.num() % 30000 == 0
    }

    pub fn to_f64(self) -> f64 {
        self.0.to_f64()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes() {
        let r = Rational::new(6, -4).unwrap();
        assert_eq!((r.num(), r.den()), (-3, 2));
        assert!(Rational::new(1, 0).is_err());
    }

    #[test]
    fn arithmetic_is_exact() {
        let a = Rational::new(1, 3).unwrap();
        let b = Rational::new(1, 6).unwrap();
        assert_eq!(a + b, Rational::new(1, 2).unwrap());
        assert_eq!(a * b, Rational::new(1, 18).unwrap());
        assert_eq!(a.checked_div(b).unwrap(), Rational::integer(2));
        assert!(a < a + b);
    }

    #[test]
    fn rounding() {
        assert_eq!(Rational::new(-1, 2).unwrap().floor(), -1);
        assert_eq!(Rational::new(5, 2).unwrap().round(), 3);
        assert_eq!(Rational::new(-5, 2).unwrap().round(), -3);
        assert_eq!(Rational::new(30000, 1001).unwrap().round(), 30);
    }

    #[test]
    fn ntsc_frames_have_no_drift() {
        let r = FrameRate::ntsc(30);
        // One hour of 29.97 is exactly 107892 frames + fractional; frame 107892 starts at 3599.9964 s
        let s = r.frame_to_seconds(107_892);
        assert_eq!(s, Rational::new(107_892 * 1001, 30000).unwrap());
        assert_eq!(r.seconds_to_frame(s), 107_892);
        assert_eq!(r.frame_to_sample(1, 48_000), 1601); // 1001/30000*48000 = 1601.6
        assert!(r.is_drop_frame_rate());
        assert!(!FrameRate::fps(25).is_drop_frame_rate());
    }

    #[test]
    fn converts_between_rates() {
        assert_eq!(FrameRate::fps(24).convert_frame(48, FrameRate::fps(60)), 120);
        assert_eq!(FrameRate::fps(60).convert_frame(1, FrameRate::fps(24)), 0);
    }

    #[test]
    fn serde_roundtrip() {
        let r = FrameRate::ntsc(24);
        let json = serde_json::to_string(&r).unwrap();
        assert_eq!(json, "[24000,1001]");
        assert_eq!(serde_json::from_str::<FrameRate>(&json).unwrap(), r);
        assert!(serde_json::from_str::<Rational>("[1,0]").is_err());
    }
}
