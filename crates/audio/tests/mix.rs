const OFF: yarumi_audio::CompSettings = yarumi_audio::CompSettings {
    threshold_db: 0.0,
    ratio: 1.0,
    attack_ms: 10.0,
    release_ms: 100.0,
    makeup_db: 0.0,
};

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};
use yarumi_audio::{AudioEngine, Mixer, Segment};

/// A 2 s, 500 Hz stereo tone in its own file per `tag` (tests run in parallel and delete their file).
fn tone(tag: &str) -> Option<PathBuf> {
    let p = std::env::temp_dir().join(format!("yarumi-audio-test-{tag}-{}.wav", std::process::id()));
    let ok = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=f=500:sample_rate=48000:d=2",
            "-ac",
            "2",
        ])
        .arg(&p)
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        Some(p)
    } else {
        eprintln!("SKIPPED: ffmpeg CLI not available");
        None
    }
}

fn rms(s: &[f32]) -> f32 {
    (s.iter().map(|x| x * x).sum::<f32>() / s.len().max(1) as f32).sqrt()
}

#[test]
fn mixer_places_segments_in_time_and_sums_overlaps() {
    let Some(p) = tone("mix") else { return };
    let mut m = Mixer::new(48_000);
    let (ta, tb) = (yarumi_core::TrackId::new(), yarumi_core::TrackId::new());
    // Segment A: timeline 0.5 s .. 1.5 s. Segment B overlaps 1.0 s .. 1.5 s.
    m.set_plan(vec![
        Segment {
            sound: p.clone().into(),
            start: 24_000,
            end: 72_000,
            source_offset: 0,
            speed: 1.0,
            keep_pitch: false,
            gain: 1.0,
            envelope: None,
            balance: [1.0, 1.0],
            track: ta,
            eq: [0.0; 3],
            comp: OFF,
            fx: Default::default(),
            bus: None,
            send: None,
        },
        Segment {
            sound: p.clone().into(),
            start: 48_000,
            end: 72_000,
            source_offset: 0,
            speed: 1.0,
            keep_pitch: false,
            gain: 0.5,
            envelope: None,
            balance: [1.0, 1.0],
            track: tb,
            eq: [0.0; 3],
            comp: OFF,
            fx: Default::default(),
            bus: None,
            send: None,
        },
    ]);
    let mut out = vec![0.0; 96_000 * 2];
    let errs = m.render(0, 96_000, &mut out);
    assert!(errs.is_empty(), "{errs:?}");
    let frames = |a: usize, b: usize| &out[a * 2..b * 2];
    assert_eq!(rms(frames(0, 23_900)), 0.0, "silence before the clip");
    let single = rms(frames(30_000, 46_000));
    assert!(single > 0.05, "tone plays: {single}");
    let both = rms(frames(50_000, 70_000));
    assert!(both > single * 1.2, "overlap is mixed: {both} vs {single}");
    assert_eq!(rms(frames(72_100, 96_000)), 0.0, "silence after");
    // Per-track peaks are post-gain: B plays at half gain.
    let (pa, pb) = (m.track_peaks()[&ta], m.track_peaks()[&tb]);
    assert!(pa > 0.05 && (pb / pa - 0.5).abs() < 0.02, "track peaks {pa} {pb}");

    // Track EQ: cutting the mids takes the 500 Hz tone down; boosting the treble leaves it alone.
    let tone_with = |m: &mut Mixer, eq: [f32; 3], comp: yarumi_audio::CompSettings| {
        m.set_plan(vec![Segment {
            sound: p.clone().into(),
            start: 0,
            end: 48_000,
            source_offset: 0,
            speed: 1.0,
            keep_pitch: false,
            gain: 1.0,
            envelope: None,
            balance: [1.0, 1.0],
            track: ta,
            eq,
            comp,
            fx: Default::default(),
            bus: None,
            send: None,
        }]);
        let mut o = vec![0.0; 96_000];
        assert!(m.render(0, 48_000, &mut o).is_empty());
        o.split_off(48_000)
    };
    let tone_rms = |m: &mut Mixer, eq: [f32; 3]| rms(&tone_with(m, eq, OFF));
    let flat = tone_rms(&mut m, [0.0; 3]);
    let cut = tone_rms(&mut m, [0.0, -12.0, 0.0]);
    let treble = tone_rms(&mut m, [0.0, 0.0, 12.0]);
    let db = |x: f32| 20.0 * (x / flat).log10();
    assert!(db(cut) < -4.0, "mid cut: {} dB", db(cut));
    assert!(
        db(treble).abs() < 1.5,
        "high shelf barely touches 500 Hz: {} dB",
        db(treble)
    );

    // Track compressor: a low threshold at 20:1 brings the tone down.
    let squash = yarumi_audio::CompSettings {
        threshold_db: -40.0,
        ratio: 20.0,
        attack_ms: 1.0,
        release_ms: 100.0,
        makeup_db: 0.0,
    };
    let squashed = rms(&tone_with(&mut m, [0.0; 3], squash));
    assert!(db(squashed) < -10.0, "compressed: {} dB", db(squashed));
    // An echo goes on after the clip, through block edges, and stops for good.
    let mut echoed = yarumi_audio::Plan::from(vec![]);
    let mut plain = tone_plan(&p, ta);
    plain.fx = yarumi_timeline::TrackFx {
        echo_ms: 500.0,
        echo: 50.0,
        ..Default::default()
    };
    echoed.segments.push(plain);
    m.set_plan(echoed);
    let mut heard = Vec::new();
    for block in 0..100 {
        let mut o = vec![0.0; 1024 * 2];
        assert!(m.render(block * 1024, 1024, &mut o).is_empty());
        heard.extend(o);
    }
    // The first echo and, on top of it, the second.
    let at = |s: usize| rms(&heard[s * 2..(s + 4800) * 2]);
    assert!(
        (at(50_000) / flat - 0.725).abs() < 0.02,
        "echo after the end: {}",
        at(50_000) / flat
    );
    assert!(at(80_000) < at(50_000) * 0.5 && at(80_000) > 0.0);
    // Master limiter: 24 dB of makeup would clip; with the limiter the mix stays under its ceiling.
    let hot = yarumi_audio::CompSettings { makeup_db: 24.0, ..OFF };
    let ceiling = 10f32.powf(yarumi_audio::LIMITER_CEILING_DB / 20.0);
    assert!(
        tone_with(&mut m, [0.0; 3], hot).iter().any(|v| v.abs() >= 1.0),
        "clips without the limiter"
    );
    m.set_plan(yarumi_audio::Plan {
        limiter: true,
        ..vec![Segment {
            sound: p.clone().into(),
            start: 0,
            end: 48_000,
            source_offset: 0,
            speed: 1.0,
            keep_pitch: false,
            gain: 1.0,
            envelope: None,
            balance: [1.0, 1.0],
            track: ta,
            eq: [0.0; 3],
            comp: hot,
            fx: Default::default(),
            bus: None,
            send: None,
        }]
        .into()
    });
    let mut limited = vec![0.0; 96_000];
    assert!(m.render(0, 48_000, &mut limited).is_empty());
    assert!(limited[48_000..].iter().all(|v| v.abs() <= ceiling + 1e-6));

    // Buses: two tracks summed into one bus at half gain; the bus is metered on its own.
    let bus = yarumi_audio::BusMix {
        id: yarumi_core::TrackId::new(),
        gain: 0.5,
        comp: OFF,
    };
    let seg = |track, bus| Segment {
        sound: p.clone().into(),
        start: 0,
        end: 48_000,
        source_offset: 0,
        speed: 1.0,
        keep_pitch: false,
        gain: 1.0,
        envelope: None,
        balance: [1.0, 1.0],
        track,
        eq: [0.0; 3],
        comp: OFF,
        fx: Default::default(),
        bus,
        send: None,
    };
    m.set_plan(vec![seg(ta, None)]);
    let mut direct = vec![0.0; 96_000];
    assert!(m.render(0, 48_000, &mut direct).is_empty());
    m.set_plan(vec![seg(ta, Some(bus)), seg(tb, Some(bus))]);
    let mut bused = vec![0.0; 96_000];
    assert!(m.render(0, 48_000, &mut bused).is_empty());
    for (d, b) in direct.iter().zip(&bused) {
        assert!((d - b).abs() < 1e-5, "2 × tone × 0.5 = tone");
    }
    let (pt, pb) = (m.track_peaks()[&ta], m.track_peaks()[&bus.id]);
    assert!((pb - pt).abs() < 1e-4, "bus peak {pb} is post-fader (track {pt})");
    // A bus compressor works on the sum.
    let squashed_bus = yarumi_audio::BusMix { comp: squash, ..bus };
    m.set_plan(vec![seg(ta, Some(squashed_bus))]);
    let mut o = vec![0.0; 96_000];
    assert!(m.render(0, 48_000, &mut o).is_empty());
    assert!(rms(&o[48_000..]) < rms(&bused[48_000..]) * 0.5, "bus compressor");
    // Aux send: the track still reaches the master directly, and a post-fader copy goes through the bus.
    m.set_plan(vec![Segment {
        send: Some((bus, 1.0)),
        ..seg(ta, None)
    }]);
    let mut sent = vec![0.0; 96_000];
    assert!(m.render(0, 48_000, &mut sent).is_empty());
    for (d, s) in direct.iter().zip(&sent) {
        assert!((d * 1.5 - s).abs() < 1e-5, "tone + tone × 0.5");
    }
    let (pt, pb) = (m.track_peaks()[&ta], m.track_peaks()[&bus.id]);
    assert!((pb - pt * 0.5).abs() < 1e-4, "send bus peak {pb} = half the track {pt}");

    // Missing files are reported, not fatal.
    m.set_plan(vec![Segment {
        sound: "Z:/missing.wav".into(),
        start: 0,
        end: 100,
        source_offset: 0,
        speed: 1.0,
        keep_pitch: false,
        gain: 1.0,
        envelope: None,
        balance: [1.0, 1.0],
        track: ta,
        eq: [0.0; 3],
        comp: OFF,
        fx: Default::default(),
        bus: None,
        send: None,
    }]);
    let errs = m.render(0, 100, &mut out[..200]);
    assert_eq!(errs.len(), 1);
    assert!(m.render(0, 100, &mut out[..200]).is_empty(), "reported once");
}

/// Hardware-dependent: needs a default output device. Prints SKIPPED otherwise.
#[test]
fn engine_clock_advances_in_real_time() {
    let engine = AudioEngine::start(None);
    let Some(rate) = engine.sample_rate() else {
        eprintln!(
            "SKIPPED: no audio output device ({})",
            engine.device().err().unwrap_or_default()
        );
        return;
    };
    assert_eq!(engine.position(), None);
    engine.play(1000, Vec::new());
    // Devices (e.g. wireless headsets) may take a moment to wake; the clock must not move until they do.
    let wake = Instant::now();
    while engine.position().unwrap() == 1000 && wake.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(5));
    }
    let (p0, t0) = (engine.position().unwrap(), Instant::now());
    std::thread::sleep(Duration::from_millis(500));
    let (p1, elapsed) = (engine.position().unwrap(), t0.elapsed().as_secs_f64());
    engine.stop();
    let advanced = (p1 - p0) as f64 / rate as f64;
    eprintln!(
        "audio clock advanced {advanced:.3}s in {elapsed:.3}s wall ({rate} Hz, wake {:?})",
        t0 - wake
    );
    assert!(
        (advanced - elapsed).abs() < 0.05,
        "clock rate off: {advanced}s in {elapsed}s"
    );
    assert_eq!(engine.position(), None);
}

#[test]
fn double_speed_plays_the_source_twice_as_fast_an_octave_up() {
    let Some(p) = tone("speed") else { return };
    let mut m = Mixer::new(48_000);
    // The 2 s, 500 Hz tone fills one second of timeline at 200 %.
    m.set_plan(vec![Segment {
        sound: p.clone().into(),
        start: 0,
        end: 48_000,
        source_offset: 0,
        speed: 2.0,
        keep_pitch: false,
        gain: 1.0,
        envelope: None,
        balance: [1.0, 1.0],
        track: yarumi_core::TrackId::new(),
        eq: [0.0; 3],
        comp: OFF,
        fx: Default::default(),
        bus: None,
        send: None,
    }]);
    // Rendered in small blocks, as playback does, so block edges are exercised.
    let mut out = Vec::new();
    for start in (0..48_000).step_by(1000) {
        let mut buf = vec![0.0; 2000];
        assert!(m.render(start, 1000, &mut buf).is_empty());
        out.extend(buf);
    }
    let left: Vec<f32> = out.iter().step_by(2).copied().collect();
    let crossings = left.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count();
    // 1000 Hz for one second: about 2000 sign changes.
    assert!((1950..=2050).contains(&crossings), "{crossings} crossings");
    assert!(rms(&left[40_000..47_000]) > 0.05, "still playing near the end");
    let _ = std::fs::remove_file(p);
}

#[test]
fn reversed_segments_play_the_source_backwards() {
    // 1 s of tone, then 1 s of silence: backwards, the silence comes first.
    let p = std::env::temp_dir().join(format!("yarumi-audio-rev-{}.wav", std::process::id()));
    let ok = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
        .arg("sine=f=500:sample_rate=48000:d=1,apad=whole_dur=2")
        .args(["-ac", "2"])
        .arg(&p)
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        return eprintln!("SKIPPED: ffmpeg CLI not available");
    }
    let mut m = Mixer::new(48_000);
    m.set_plan(vec![Segment {
        sound: p.clone().into(),
        start: 0,
        end: 96_000,
        source_offset: 96_000,
        speed: -1.0,
        keep_pitch: false,
        gain: 1.0,
        envelope: None,
        balance: [1.0, 1.0],
        track: yarumi_core::TrackId::new(),
        eq: [0.0; 3],
        comp: OFF,
        fx: Default::default(),
        bus: None,
        send: None,
    }]);
    let mut out = Vec::new();
    for start in (0..96_000).step_by(1000) {
        let mut buf = vec![0.0; 2000];
        assert!(m.render(start, 1000, &mut buf).is_empty());
        out.extend(buf);
    }
    let left: Vec<f32> = out.iter().step_by(2).copied().collect();
    assert!(
        rms(&left[2_000..46_000]) < 0.001,
        "silence first: {}",
        rms(&left[2_000..46_000])
    );
    assert!(
        rms(&left[50_000..94_000]) > 0.05,
        "then the tone: {}",
        rms(&left[50_000..94_000])
    );
    let crossings = left[50_000..94_000]
        .windows(2)
        .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
        .count();
    assert!(
        (900..=935).contains(&crossings),
        "still 500 Hz (1000 sign changes a second): {crossings} in 0.917 s"
    );
    let _ = std::fs::remove_file(p);
}

#[test]
fn a_constant_200_percent_ramp_doubles_the_pitch_in_one_segment() {
    use yarumi_project::{Asset, AssetSource, Project};
    use yarumi_timeline::{Clip, Prop, Sequence};
    let Some(p) = tone("ramp") else {
        return eprintln!("SKIPPED: ffmpeg CLI not available");
    };
    let info = yarumi_media::probe(&p).expect("probe the tone");
    let mut project = Project::new("ramp");
    let aid = yarumi_core::AssetId::new();
    project.assets.push(Asset {
        id: aid,
        name: "tone".into(),
        source: AssetSource::Media { path: p.clone(), info },
    });
    let mut seq = Sequence::new("S", yarumi_core::FrameRate::fps(25), 1920, 1080);
    let mut c = Clip::new(aid, "tone", 0, 25, Some(50));
    c.params.get_mut(Prop::Ramp).value = 200.0;
    seq.tracks[3].clips.push(c);
    let segs = yarumi_audio::plan(&project, &seq, 48_000).segments;
    assert_eq!(segs.len(), 1, "constant ramp: one run");
    assert_eq!((segs[0].speed, segs[0].end), (2.0, 48_000));
    let mut m = Mixer::new(48_000);
    m.set_plan(segs);
    let mut out = Vec::new();
    for start in (0..48_000).step_by(1000) {
        let mut buf = vec![0.0; 2000];
        m.render(start, 1000, &mut buf);
        out.extend(buf);
    }
    let left: Vec<f32> = out.iter().step_by(2).copied().collect();
    let crossings = left[2_000..46_000]
        .windows(2)
        .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
        .count();
    assert!(
        (1800..=1870).contains(&crossings),
        "500 Hz at 200 % ≈ 1000 Hz: {crossings} sign changes in 0.917 s"
    );
    let _ = std::fs::remove_file(p);
}

/// Renders `seq`'s audio plan for its first `samples` samples (left channel), in playback-sized blocks.
fn render_plan(project: &yarumi_project::Project, seq: &yarumi_timeline::Sequence, samples: i64) -> Vec<f32> {
    let mut m = Mixer::new(48_000);
    m.set_plan(yarumi_audio::plan(project, seq, 48_000));
    let mut out = Vec::new();
    for start in (0..samples).step_by(1000) {
        let mut buf = vec![0.0; 2000];
        m.render(start, 1000, &mut buf);
        out.extend(buf);
    }
    out.iter().step_by(2).copied().collect()
}

fn crossings(s: &[f32]) -> usize {
    s.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count()
}

/// A tone file as a one-clip project; the clip is 25 frames (1 s at 25 fps) on the first audio track.
fn tone_clip(p: &std::path::Path) -> (yarumi_project::Project, yarumi_timeline::Sequence) {
    use yarumi_project::{Asset, AssetSource, Project};
    use yarumi_timeline::{Clip, Sequence, TrackKind};
    let info = yarumi_media::probe(p).expect("probe the tone");
    let mut project = Project::new("t");
    let aid = yarumi_core::AssetId::new();
    project.assets.push(Asset {
        id: aid,
        name: "tone".into(),
        source: AssetSource::Media {
            path: p.to_path_buf(),
            info,
        },
    });
    let mut seq = Sequence::new("S", yarumi_core::FrameRate::fps(25), 1920, 1080);
    let t = seq.tracks.iter_mut().find(|t| t.kind == TrackKind::Audio).unwrap();
    t.clips.push(Clip::new(aid, "tone", 0, 25, Some(50)));
    (project, seq)
}

fn first_clip(seq: &mut yarumi_timeline::Sequence) -> &mut yarumi_timeline::Clip {
    seq.tracks.iter_mut().flat_map(|t| t.clips.iter_mut()).next().unwrap()
}

/// Measured, not listened to: keyed volume from −40 dB to 0 dB rises smoothly by about 40 dB.
#[test]
fn keyed_volume_rises_by_the_keyed_amount() {
    use yarumi_timeline::Prop;
    let Some(p) = tone("envelope") else { return };
    let (project, mut seq) = tone_clip(&p);
    let vol = first_clip(&mut seq).params.get_mut(Prop::Volume);
    vol.set_animated(0, true);
    vol.set(0, -40.0);
    vol.set(24, 0.0);
    let left = render_plan(&project, &seq, 48_000);
    let blocks: Vec<f32> = (0..5).map(|i| rms(&left[i * 9_600..(i + 1) * 9_600])).collect();
    assert!(
        blocks.windows(2).all(|w| w[1] > w[0] * 1.5),
        "rises block by block: {blocks:?}"
    );
    // First 20 ms near −40 dB, last 20 ms at 0 dB (500 Hz sine at 1/8 amplitude, RMS 0.088, through the
    // centre-pan law's −3 dB: 0.0625).
    let (head, tail) = (rms(&left[..960]), rms(&left[46_080..47_040]));
    let db = 20.0 * (tail / head).log10();
    assert!((34.0..=41.0).contains(&db), "{db:.1} dB rise ({head} → {tail})");
    assert!((tail - 0.0625).abs() < 0.006, "full level at the end: {tail}");
    let _ = std::fs::remove_file(p);
}

/// A keyed ramp from 100 % to 200 % raises the pitch from 500 Hz toward 1000 Hz across the clip,
/// forwards and reversed.
#[test]
fn keyed_ramps_raise_the_pitch_over_time_forwards_and_reversed() {
    use yarumi_timeline::Prop;
    let Some(p) = tone("keyed-ramp") else { return };
    for reversed in [false, true] {
        let (project, mut seq) = tone_clip(&p);
        let c = first_clip(&mut seq);
        c.reversed = reversed;
        let ramp = c.params.get_mut(Prop::Ramp);
        ramp.set_animated(0, true);
        ramp.set(0, 100.0);
        ramp.set(24, 200.0);
        let left = render_plan(&project, &seq, 48_000);
        // Crossings per 0.2 s: 200 at 500 Hz, 400 at 1000 Hz.
        let (head, tail) = (crossings(&left[0..9_600]), crossings(&left[38_400..48_000]));
        eprintln!("reversed={reversed}: {head} then {tail}");
        assert!(
            (200..=250).contains(&head),
            "reversed={reversed}: starts near 500 Hz: {head}"
        );
        assert!(
            (340..=400).contains(&tail),
            "reversed={reversed}: ends near 1000 Hz: {tail}"
        );
        assert!(rms(&left[38_400..47_000]) > 0.05, "still sounding at the end");
    }
    let _ = std::fs::remove_file(p);
}

fn peak(s: &[f32]) -> f32 {
    s.iter().fold(0f32, |m, v| m.max(v.abs()))
}

/// −6 dB is 10^(−6/20) = 0.501 of the amplitude, at every stage: clip gain, volume, track, bus and master.
#[test]
fn six_db_down_is_half_the_amplitude_at_every_stage() {
    use yarumi_timeline::Prop;
    let Some(p) = tone("six") else { return };
    let (project, seq) = tone_clip(&p);
    let full = render_plan(&project, &seq, 48_000);
    type Change = fn(&mut yarumi_timeline::Sequence);
    let stages: [(&str, Change); 5] = [
        ("gain", |s| first_clip(s).gain = -6.0),
        ("volume", |s| first_clip(s).params.get_mut(Prop::Volume).value = -6.0),
        ("track", |s| s.tracks[3].volume = -6.0),
        ("bus", |s| {
            let bus = yarumi_timeline::Bus {
                id: yarumi_core::TrackId::new(),
                name: "b".into(),
                volume: -6.0,
                muted: false,
                comp: Default::default(),
            };
            s.tracks[3].bus = Some(bus.id);
            s.buses.push(bus);
        }),
        ("master", |s| s.master = -6.0),
    ];
    for (name, change) in stages {
        let mut s = seq.clone();
        change(&mut s);
        let quiet = render_plan(&project, &s, 48_000);
        let ratio = peak(&quiet) / peak(&full);
        assert!((ratio - 0.5012).abs() < 0.0005, "{name}: {ratio}");
        for (a, b) in full.iter().zip(&quiet) {
            assert!((a * 0.501_187 - b).abs() < 1e-5, "{name}: only the level changes");
        }
    }
    let mut s = seq.clone();
    first_clip(&mut s).muted = true;
    assert_eq!(peak(&render_plan(&project, &s, 48_000)), 0.0);
    let mut s = seq.clone();
    (first_clip(&mut s).fade_in, first_clip(&mut s).fade_out) = (10, 5);
    let faded = render_plan(&project, &s, 48_000);
    // 1920 samples a frame: half way up at frame 5, full from 10 to 20, half way down at 22.5.
    let near = |f: f64| peak(&faded[(f * 1920.0) as usize - 100..][..200]) / peak(&full);
    assert!(
        (near(5.0) - 0.5).abs() < 0.02 && (near(22.5) - 0.5).abs() < 0.03,
        "{} {}",
        near(5.0),
        near(22.5)
    );
    assert!((near(15.0) - 1.0).abs() < 0.01 && peak(&faded[..20]) < 0.001);
    let _ = std::fs::remove_file(p);
}

/// Changes while playing are faded in: the biggest step between two samples stays the tone's own.
#[test]
fn a_change_while_playing_does_not_click() {
    let Some(p) = tone("click") else { return };
    let (project, seq) = tone_clip(&p);
    let mut quiet = seq.clone();
    quiet.tracks[3].volume = -30.0;
    let mut bass = seq.clone();
    bass.tracks[3].eq = [12.0, -12.0, 0.0];
    let mut silent = seq.clone();
    silent.tracks[3].muted = true;
    let step = |s: &[f32]| s.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
    let own = step(&render_plan(&project, &seq, 24_000));
    let mut m = Mixer::new(48_000);
    let mut out = Vec::new();
    let mut levels = Vec::new();
    for (k, s) in [&seq, &quiet, &seq, &bass, &seq, &silent, &seq].into_iter().enumerate() {
        m.set_plan(yarumi_audio::plan(&project, s, 48_000));
        for b in 0..6 {
            let mut buf = vec![0.0; 1024];
            // Changes land at different points of the tone's wave.
            assert!(m.render(((k * 6 + b) * 512) as i64, 512, &mut buf).is_empty());
            let left: Vec<f32> = buf.iter().step_by(2).copied().collect();
            if b == 5 {
                levels.push(peak(&left));
            }
            out.extend(left);
        }
    }
    assert!(step(&out) < own * 1.5, "{} against the tone's own {own}", step(&out));
    assert!(
        levels[1] < levels[0] * 0.05 && levels[5] == 0.0 && (levels[6] / levels[0] - 1.0).abs() < 0.01,
        "{levels:?}"
    );
    let _ = std::fs::remove_file(p);
}

/// A nest sounds like its sequence, with its tracks' EQ, buses and master, under the outer clip's own fades and volume.
#[test]
fn a_nest_keeps_its_own_mix() {
    use yarumi_project::{Asset, AssetSource};
    use yarumi_timeline::{Clip, Prop, Sequence};
    let Some(p) = tone("nest") else { return };
    let (mut project, mut inner) = tone_clip(&p);
    inner.tracks[3].eq = [0.0, -12.0, 0.0];
    inner.tracks[3].pan = -1.0;
    inner.master = -3.0;
    let alone = render_plan(&project, &inner, 48_000);
    let nest = yarumi_core::AssetId::new();
    project.assets.push(Asset {
        id: nest,
        name: "nest".into(),
        source: AssetSource::Sequence { id: inner.id },
    });
    project.sequences = vec![inner];
    let mut outer = Sequence::new("outer", yarumi_core::FrameRate::fps(25), 1920, 1080);
    outer.tracks[3].clips.push(Clip::new(nest, "nest", 0, 25, Some(25)));
    let nested = render_plan(&project, &outer, 48_000);
    for (a, b) in alone.iter().zip(&nested) {
        assert!((a - b).abs() < 1e-6);
    }
    let vol = first_clip(&mut outer).params.get_mut(Prop::Volume);
    vol.set_animated(0, true);
    vol.set(0, 0.0);
    vol.set(24, -40.0);
    let down = render_plan(&project, &outer, 48_000);
    assert!(
        peak(&down[46_000..]) < peak(&alone[46_000..]) * 0.02,
        "the nest's volume keys work"
    );
    let _ = std::fs::remove_file(p);
}

/// The drawn wave is the file's: tone, then silence; the other way round when reversed; twice as short at 200 %.
#[test]
fn waveforms_follow_trim_speed_and_direction() {
    let p = std::env::temp_dir().join(format!("yarumi-audio-peaks-{}.wav", std::process::id()));
    let ok = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
        .arg("sine=f=500:sample_rate=48000:d=1,apad=whole_dur=2")
        .args(["-ac", "2"])
        .arg(&p)
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        return eprintln!("SKIPPED: ffmpeg CLI not available");
    }
    let peaks = yarumi_audio::Peaks::make(&p, 2.0, &mut || true).unwrap().unwrap();
    assert!(
        (peaks.between(0.0, 40_000.0)[1] - 0.0884).abs() < 0.002,
        "1/8, 3 dB down in each channel"
    );
    let (project, mut seq) = tone_clip(&p);
    // Drawn 100 columns wide over the 2 s from the clip's start; which columns are taller than a line.
    let drawn = |seq: &yarumi_timeline::Sequence| -> Vec<bool> {
        let s = yarumi_audio::clip_sound(&project, seq, 3, 0, 48_000);
        let px = yarumi_audio::draw_wave(&s, &peaks, 0.0, 960.0, 100, 60, [255; 3]);
        (0..100)
            .map(|x| (0..60).filter(|y| px[(y * 100 + x) * 4 + 3] > 0).count() > 3)
            .collect()
    };
    let loud = |v: &[bool]| (v.iter().position(|b| *b), v.iter().filter(|b| **b).count());
    first_clip(&mut seq).duration = 50;
    let (at, n) = loud(&drawn(&seq));
    assert!(at == Some(0) && (50..=51).contains(&n), "{at:?} {n}");
    let mut trimmed = seq.clone();
    (first_clip(&mut trimmed).source_in, first_clip(&mut trimmed).duration) = (15, 35);
    let (at, n) = loud(&drawn(&trimmed));
    assert!(
        at == Some(0) && (19..=21).contains(&n),
        "10 of the tone's 25 frames are left: {n}"
    );
    let mut back = seq.clone();
    first_clip(&mut back).set_reversed(true);
    let (at, n) = loud(&drawn(&back));
    assert!((49..=51).contains(&at.unwrap()) && (49..=51).contains(&n), "{at:?} {n}");
    let mut fast = seq.clone();
    first_clip(&mut fast).set_speed(2.0);
    let (at, n) = loud(&drawn(&fast));
    assert!(at == Some(0) && (24..=26).contains(&n), "{n}");
    first_clip(&mut seq).gain = -60.0;
    assert_eq!(loud(&drawn(&seq)).1, 0, "quiet clips look quiet");
    let _ = std::fs::remove_file(p);
}

/// The first second of a file, on a track.
fn tone_plan(path: &std::path::Path, track: yarumi_core::TrackId) -> Segment {
    Segment {
        sound: path.to_path_buf().into(),
        start: 0,
        end: 48_000,
        source_offset: 0,
        speed: 1.0,
        keep_pitch: false,
        gain: 1.0,
        envelope: None,
        balance: [1.0, 1.0],
        track,
        eq: [0.0; 3],
        comp: OFF,
        fx: Default::default(),
        bus: None,
        send: None,
    }
}

#[test]
fn sound_at_another_speed_can_keep_its_pitch() {
    let Some(p) = tone("pitch") else { return };
    let track = yarumi_core::TrackId::new();
    // Rising edges of the 500 Hz tone in the second half of a second.
    let pitch = |speed: f64, keep_pitch, offset| {
        let mut m = Mixer::new(48_000);
        m.set_plan(vec![Segment {
            speed,
            keep_pitch,
            source_offset: offset,
            ..tone_plan(&p, track)
        }]);
        let mut heard = Vec::new();
        for block in 0..48 {
            let mut o = vec![0.0; 1000 * 2];
            assert!(m.render(block * 1000, 1000, &mut o).is_empty());
            heard.extend(o.into_iter().step_by(2));
        }
        heard[24_000..].windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as i32
    };
    let near = |a: i32, b: i32| (a - b).abs() <= 2;
    assert!(near(pitch(0.5, false, 0), 125) && near(pitch(0.5, true, 0), 250));
    assert!(near(pitch(0.8, true, 0), 250));
    assert!(near(pitch(-0.8, true, 47_000), 250), "backwards too");
}

/// A tone that never stops is noise to it, so its level tells how much is taken out, at any speed and in a nest.
#[test]
fn steady_noise_is_turned_down_in_every_kind_of_clip() {
    let Some(p) = tone("denoise") else { return };
    let track = yarumi_core::TrackId::new();
    let level = |seg: Segment, db: f64| {
        let mut seg = seg;
        seg.fx.denoise_db = db;
        let mut m = Mixer::new(48_000);
        m.set_plan(vec![seg]);
        let mut heard = Vec::new();
        for block in 0..80 {
            let mut o = vec![0.0; 512 * 2];
            assert!(m.render(block * 512, 512, &mut o).is_empty());
            heard.extend(o);
        }
        rms(&heard[8000 * 2..38_000 * 2])
    };
    let plain = tone_plan(&p, track);
    let with = |change: &dyn Fn(&mut Segment)| {
        let mut s = plain.clone();
        change(&mut s);
        s
    };
    let kinds = [
        ("plain", plain.clone()),
        ("faster", with(&|s| s.speed = 1.5)),
        ("at its pitch", with(&|s| (s.speed, s.keep_pitch) = (1.5, true))),
        ("backwards", with(&|s| (s.speed, s.source_offset) = (-1.0, 90_000))),
        (
            "nested",
            with(&|s| s.sound = yarumi_audio::Sound::Nest(std::sync::Arc::new(vec![plain.clone()].into()))),
        ),
    ];
    for (what, seg) in kinds {
        let (off, on) = (level(seg.clone(), 0.0), level(seg, 12.0));
        let by = 20.0 * (on / off).log10();
        eprintln!("{what}: {by:.1} dB");
        assert!((by + 12.0).abs() < 1.0, "{what}: {by} dB");
    }
    let _ = std::fs::remove_file(p);
}
