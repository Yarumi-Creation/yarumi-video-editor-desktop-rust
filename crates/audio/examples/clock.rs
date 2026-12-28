//! Prints the audio master clock while playing silence: `cargo run -p yarumi-audio --example clock`.
use std::time::{Duration, Instant};
fn main() {
    let e = yarumi_audio::AudioEngine::start(None);
    println!("{:?}", e.device());
    let t = Instant::now();
    e.play(0, Vec::new());
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(50));
        println!(
            "{:6.3}s wall  pos {:?}  underruns {}",
            t.elapsed().as_secs_f64(),
            e.position(),
            e.underruns()
        );
    }
}
