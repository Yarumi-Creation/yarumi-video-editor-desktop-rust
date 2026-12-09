//! Local speech-to-text with whisper.cpp: the audio is decoded with FFmpeg, resampled to 16 kHz mono and
//! transcribed on this machine's CPU with a ggml model file the user picks (for example `ggml-base.en.bin`
//! from the whisper.cpp project). Nothing is sent over the network; media files are only read.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use yarumi_timeline::Cue;

const RATE: u32 = 16_000;

/// Whether transcription was built in, or why not.
pub fn available() -> Result<(), String> {
    if cfg!(feature = "whisper") {
        Ok(())
    } else {
        Err("this build of Yarumi was made without whisper.cpp (cargo feature \"whisper\")".into())
    }
}

/// Mono 16 kHz samples of `media` from `from_s` for `len_s` seconds.
fn samples(media: &Path, from_s: f64, len_s: f64) -> Result<Vec<f32>, String> {
    let mut d = yarumi_media::AudioDecoder::open(media, RATE).map_err(|e| e.to_string())?;
    let start = (from_s * RATE as f64).round() as i64;
    let n = (len_s * RATE as f64).round().max(0.0) as usize;
    let stereo = d.read(start, n).map_err(|e| e.to_string())?;
    Ok(stereo.as_chunks::<2>().0.iter().map(|s| (s[0] + s[1]) / 2.0).collect())
}

/// Transcribes `len_s` seconds of `media`'s sound from `from_s`, with the model at `model`. `language` is
/// an ISO code ("en") or `None` to detect it. Cue times are relative to `from_s`. `progress` gets 0..100;
/// setting `cancel` stops it early with an error.
pub fn transcribe(
    model: &Path,
    media: &Path,
    (from_s, len_s): (f64, f64),
    language: Option<&str>,
    progress: impl FnMut(i32) + 'static,
    cancel: Arc<AtomicBool>,
) -> Result<Vec<Cue>, String> {
    available()?;
    let audio = samples(media, from_s, len_s)?;
    if audio.iter().all(|s| *s == 0.0) {
        return Err("the range has no sound".into());
    }
    run(model, &audio, language, progress, cancel)
}

/// Audio is transcribed in pieces this long, so cancelling takes effect between pieces.
// shortcut: whisper-rs 0.16's safe abort callback aborts at once, so it is not used; a word spoken across a
// piece boundary can be split or lost. Use the abort callback once a fixed whisper-rs is out.
const PIECE_S: usize = 120;

#[cfg(feature = "whisper")]
fn run(
    model: &Path,
    audio: &[f32],
    language: Option<&str>,
    progress: impl FnMut(i32) + 'static,
    cancel: Arc<AtomicBool>,
) -> Result<Vec<Cue>, String> {
    use std::cell::RefCell;
    use std::rc::Rc;
    use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};
    // whisper.cpp logs to stderr unless its log hook is installed (it then goes to the unused `log` facade).
    static QUIET: std::sync::Once = std::sync::Once::new();
    QUIET.call_once(whisper_rs::install_logging_hooks);
    let name = model
        .file_name()
        .map_or_else(|| model.display().to_string(), |n| n.to_string_lossy().into());
    let ctx = WhisperContext::new_with_params(model, WhisperContextParameters::default())
        .map_err(|e| format!("could not load the model {name}: {e}"))?;
    let mut state = ctx.create_state().map_err(|e| e.to_string())?;
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    let progress = Rc::new(RefCell::new(progress));
    let pieces: Vec<&[f32]> = audio.chunks(PIECE_S * RATE as usize).collect();
    let mut cues = Vec::new();
    for (k, piece) in pieces.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("transcription cancelled".into());
        }
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_language(Some(language.unwrap_or("auto")));
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_special(false);
        params.set_print_timestamps(false);
        params.set_n_threads(threads as i32);
        let (p, n) = (progress.clone(), pieces.len() as i32);
        params.set_progress_callback_safe(move |pct: i32| (p.borrow_mut())((k as i32 * 100 + pct) / n));
        state
            .full(params, piece)
            .map_err(|e| format!("whisper.cpp failed: {e}"))?;
        let offset_ms = (k * PIECE_S * 1000) as i64;
        for i in 0..state.full_n_segments() {
            let Some(seg) = state.get_segment(i) else { continue };
            let text = seg.to_str_lossy().map_err(|e| e.to_string())?.trim().to_string();
            // Centiseconds; whisper marks non-speech like "[BLANK_AUDIO]".
            if text.is_empty() || (text.starts_with('[') && text.ends_with(']')) {
                continue;
            }
            // whisper pads each piece to 30 s windows, so its last timestamp can run past the sound.
            let piece_ms = (piece.len() as i64 * 1000) / RATE as i64;
            let ms = |t: i64| offset_ms + (t * 10).clamp(0, piece_ms);
            cues.push(Cue {
                start_ms: ms(seg.start_timestamp()),
                end_ms: ms(seg.end_timestamp()),
                text,
            });
        }
    }
    (progress.borrow_mut())(100);
    Ok(cues)
}

#[cfg(not(feature = "whisper"))]
fn run(
    _: &Path,
    _: &[f32],
    _: Option<&str>,
    _: impl FnMut(i32) + 'static,
    _: Arc<AtomicBool>,
) -> Result<Vec<Cue>, String> {
    available().map(|_| Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs a model: set YARUMI_WHISPER_MODEL to a ggml .bin file (otherwise prints SKIPPED). Uses the
    /// Windows speech synthesiser to make a known sentence, so it also skips elsewhere.
    #[test]
    fn transcribes_a_spoken_sentence_with_its_timing() {
        let Some(model) = std::env::var_os("YARUMI_WHISPER_MODEL") else {
            return eprintln!("SKIPPED: set YARUMI_WHISPER_MODEL to a whisper.cpp ggml model");
        };
        let wav = std::env::temp_dir().join(format!("yarumi-whisper-{}.wav", std::process::id()));
        let script = format!(
            "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
             $s.SetOutputToWaveFile('{}'); $s.Speak('The quick brown fox jumps over the lazy dog.'); $s.Dispose()",
            wav.display()
        );
        let ok = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", &script])
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            return eprintln!("SKIPPED: no speech synthesiser to make test audio");
        }
        let cues = transcribe(
            Path::new(&model),
            &wav,
            (0.0, 10.0),
            Some("en"),
            |_| {},
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
        let text = cues
            .iter()
            .map(|c| c.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        eprintln!("{cues:?}");
        for word in ["quick", "brown", "fox", "lazy", "dog"] {
            assert!(text.contains(word), "{word} in {text:?}");
        }
        assert!(cues[0].start_ms < 1000 && cues.last().unwrap().end_ms <= 10_000);
        let cancelled = transcribe(
            Path::new(&model),
            &wav,
            (0.0, 10.0),
            Some("en"),
            |_| {},
            Arc::new(AtomicBool::new(true)),
        );
        assert!(cancelled.is_err(), "{cancelled:?}");
        let _ = std::fs::remove_file(wav);
    }
}
