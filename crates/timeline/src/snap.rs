/// Returns the candidate nearest to `frame` within `threshold` frames, or `frame` itself.
pub fn snap(frame: i64, candidates: impl IntoIterator<Item = i64>, threshold: i64) -> i64 {
    candidates
        .into_iter()
        .map(|c| ((c - frame).abs(), c))
        .filter(|(d, _)| *d <= threshold)
        .min()
        .map_or(frame, |(_, c)| c)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snaps_to_nearest_within_threshold() {
        assert_eq!(snap(100, [90, 104, 200], 5), 104);
        assert_eq!(snap(100, [90, 200], 5), 100);
        assert_eq!(snap(100, [97, 103], 5), 97); // tie -> earlier
    }
}
