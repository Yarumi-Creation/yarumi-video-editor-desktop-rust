use yarumi_core::{AssetId, ClipId, FrameRate, TrackId};
use yarumi_timeline::{Clip, Edge, EditCommand as C, EditError, Editor, LinkId, PlaceMode, Sequence, TrackKind};

fn editor() -> (Editor, TrackId) {
    let seq = Sequence::new("Seq", FrameRate::fps(25), 1920, 1080);
    let v1 = seq.tracks[0].id;
    (Editor::new(seq), v1)
}

/// Clip of `dur` frames at `start`, backed by a 100-frame source with `src_in` offset.
fn clip(start: i64, dur: i64, src_in: i64) -> Clip {
    let mut c = Clip::new(AssetId::new(), "c", start, dur, Some(100));
    c.source_in = src_in;
    c
}

fn place(ed: &mut Editor, t: TrackId, c: Clip, mode: PlaceMode) -> ClipId {
    let id = c.id;
    ed.execute(C::Place {
        track: t,
        clip: c,
        mode,
    })
    .unwrap();
    id
}

/// (start, duration, source_in) of every clip on track `ti`.
fn layout(ed: &Editor, ti: usize) -> Vec<(i64, i64, i64)> {
    ed.sequence().tracks[ti]
        .clips
        .iter()
        .map(|c| (c.start, c.duration, c.source_in))
        .collect()
}

#[test]
fn default_sequence_has_v3_a2_and_v1_a1_targeted() {
    let (ed, _) = editor();
    let names: Vec<_> = ed.sequence().tracks.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["V1", "V2", "V3", "A1", "A2"]);
    let targeted: Vec<_> = ed
        .sequence()
        .tracks
        .iter()
        .filter(|t| t.targeted)
        .map(|t| t.name.as_str())
        .collect();
    assert_eq!(targeted, ["V1", "A1"]);
}

#[test]
fn overwrite_trims_and_splits_existing_material() {
    let (mut ed, v1) = editor();
    place(&mut ed, v1, clip(0, 50, 0), PlaceMode::Overwrite);
    place(&mut ed, v1, clip(10, 10, 0), PlaceMode::Overwrite);
    assert_eq!(layout(&ed, 0), [(0, 10, 0), (10, 10, 0), (20, 30, 20)]);
    // Overwrite fully covering a clip removes it.
    place(&mut ed, v1, clip(5, 20, 0), PlaceMode::Overwrite);
    assert_eq!(layout(&ed, 0), [(0, 5, 0), (5, 20, 0), (25, 25, 25)]);
    ed.sequence().validate().unwrap();
}

#[test]
fn insert_splits_and_pushes_right() {
    let (mut ed, v1) = editor();
    place(&mut ed, v1, clip(0, 50, 0), PlaceMode::Overwrite);
    place(&mut ed, v1, clip(60, 10, 0), PlaceMode::Overwrite);
    place(&mut ed, v1, clip(20, 5, 0), PlaceMode::Insert);
    assert_eq!(layout(&ed, 0), [(0, 20, 0), (20, 5, 0), (25, 30, 20), (65, 10, 0)]);
}

#[test]
fn place_rejects_clip_longer_than_source() {
    let (mut ed, v1) = editor();
    let err = ed.execute(C::Place {
        track: v1,
        clip: clip(0, 90, 20),
        mode: PlaceMode::Overwrite,
    });
    assert!(matches!(err, Err(EditError::InvalidClip(_))));
    assert!(ed.undo_label().is_none());
}

#[test]
fn razor_and_ripple_delete() {
    let (mut ed, v1) = editor();
    let a = place(&mut ed, v1, clip(0, 40, 0), PlaceMode::Overwrite);
    place(&mut ed, v1, clip(40, 10, 0), PlaceMode::Overwrite);
    ed.execute(C::Razor { clip: a, at: 15 }).unwrap();
    assert_eq!(layout(&ed, 0), [(0, 15, 0), (15, 25, 15), (40, 10, 0)]);
    assert_eq!(ed.execute(C::Razor { clip: a, at: 0 }), Err(EditError::NoOp));
    let mid = ed.sequence().tracks[0].clips[1].id;
    ed.execute(C::Delete {
        clips: vec![mid],
        ripple: true,
    })
    .unwrap();
    assert_eq!(layout(&ed, 0), [(0, 15, 0), (15, 10, 0)]);
    let last = ed.sequence().tracks[0].clips[1].id;
    ed.execute(C::Delete {
        clips: vec![a],
        ripple: false,
    })
    .unwrap();
    assert_eq!(ed.sequence().tracks[0].clips[0].id, last);
    assert_eq!(layout(&ed, 0), [(15, 10, 0)]);
}

#[test]
fn trim_respects_source_and_neighbours() {
    let (mut ed, v1) = editor();
    let a = place(&mut ed, v1, clip(0, 20, 10), PlaceMode::Overwrite);
    place(&mut ed, v1, clip(30, 10, 0), PlaceMode::Overwrite);
    // Tail extension is stopped by the next clip at 30.
    ed.execute(C::Trim {
        clip: a,
        edge: Edge::Tail,
        delta: 100,
        ripple: false,
    })
    .unwrap();
    assert_eq!(layout(&ed, 0)[0], (0, 30, 10));
    // Head can't go before source frame 0 or timeline frame 0.
    ed.execute(C::Trim {
        clip: a,
        edge: Edge::Head,
        delta: -50,
        ripple: false,
    })
    .unwrap_err();
    ed.execute(C::Trim {
        clip: a,
        edge: Edge::Head,
        delta: 5,
        ripple: false,
    })
    .unwrap();
    assert_eq!(layout(&ed, 0)[0], (5, 25, 15));
    // Duration never drops below one frame.
    ed.execute(C::Trim {
        clip: a,
        edge: Edge::Tail,
        delta: -1000,
        ripple: false,
    })
    .unwrap();
    assert_eq!(layout(&ed, 0)[0], (5, 1, 15));
}

#[test]
fn ripple_trim_moves_following_clips() {
    let (mut ed, v1) = editor();
    let a = place(&mut ed, v1, clip(0, 20, 10), PlaceMode::Overwrite);
    place(&mut ed, v1, clip(20, 10, 0), PlaceMode::Overwrite);
    ed.execute(C::Trim {
        clip: a,
        edge: Edge::Tail,
        delta: 30,
        ripple: true,
    })
    .unwrap();
    assert_eq!(layout(&ed, 0), [(0, 50, 10), (50, 10, 0)]);
    ed.execute(C::Trim {
        clip: a,
        edge: Edge::Head,
        delta: 5,
        ripple: true,
    })
    .unwrap();
    assert_eq!(layout(&ed, 0), [(0, 45, 15), (45, 10, 0)]);
    // Source limit: 100 - 15 = 85 frames max.
    ed.execute(C::Trim {
        clip: a,
        edge: Edge::Tail,
        delta: 1000,
        ripple: true,
    })
    .unwrap();
    assert_eq!(layout(&ed, 0), [(0, 85, 15), (85, 10, 0)]);
}

#[test]
fn rolling_edit_moves_the_cut() {
    let (mut ed, v1) = editor();
    let a = place(&mut ed, v1, clip(0, 20, 0), PlaceMode::Overwrite);
    place(&mut ed, v1, clip(20, 20, 5), PlaceMode::Overwrite);
    ed.execute(C::Roll { clip: a, delta: -3 }).unwrap();
    assert_eq!(layout(&ed, 0), [(0, 17, 0), (17, 23, 2)]);
    // Right clip only has 2 frames of handle before its in point.
    ed.execute(C::Roll { clip: a, delta: -100 }).unwrap();
    assert_eq!(layout(&ed, 0), [(0, 15, 0), (15, 25, 0)]);
}

#[test]
fn slip_and_slide() {
    let (mut ed, v1) = editor();
    place(&mut ed, v1, clip(0, 20, 0), PlaceMode::Overwrite);
    let b = place(&mut ed, v1, clip(20, 20, 10), PlaceMode::Overwrite);
    place(&mut ed, v1, clip(40, 20, 10), PlaceMode::Overwrite);
    ed.execute(C::Slip { clip: b, delta: -4 }).unwrap();
    assert_eq!(layout(&ed, 0)[1], (20, 20, 6));
    ed.execute(C::Slip { clip: b, delta: 1000 }).unwrap();
    assert_eq!(layout(&ed, 0)[1], (20, 20, 80));
    ed.execute(C::Slide { clip: b, delta: 5 }).unwrap();
    assert_eq!(layout(&ed, 0), [(0, 25, 0), (25, 20, 80), (45, 15, 15)]);
    // Next clip has only 15 frames of head handle, which bounds the slide to -15.
    ed.execute(C::Slide { clip: b, delta: -1000 }).unwrap();
    assert_eq!(layout(&ed, 0), [(0, 10, 0), (10, 20, 80), (30, 30, 0)]);
    ed.sequence().validate().unwrap();
}

#[test]
fn move_overwrites_destination_and_rejects_wrong_kind() {
    let (mut ed, v1) = editor();
    let v2 = ed.sequence().tracks[1].id;
    let a1 = ed.sequence().tracks[3].id;
    let a = place(&mut ed, v1, clip(0, 10, 0), PlaceMode::Overwrite);
    place(&mut ed, v2, clip(0, 30, 0), PlaceMode::Overwrite);
    ed.execute(C::Move {
        clip: a,
        track: v2,
        start: 5,
    })
    .unwrap();
    assert!(layout(&ed, 0).is_empty());
    assert_eq!(layout(&ed, 1), [(0, 5, 0), (5, 10, 0), (15, 15, 15)]);
    assert_eq!(
        ed.execute(C::Move {
            clip: a,
            track: a1,
            start: 0
        }),
        Err(EditError::KindMismatch)
    );
    ed.execute(C::Move {
        clip: a,
        track: v2,
        start: -50,
    })
    .unwrap();
    assert_eq!(ed.sequence().clip(a).unwrap().start, 0);
}

#[test]
fn linked_clips_move_trim_and_split_together() {
    let (mut ed, v1) = editor();
    let a1 = ed.sequence().tracks[3].id;
    let link = LinkId::new();
    let mut v = clip(0, 20, 0);
    v.link = Some(link);
    let mut a = clip(0, 20, 0);
    a.link = Some(link);
    let (vid, aid) = (v.id, a.id);
    place(&mut ed, v1, v, PlaceMode::Overwrite);
    place(&mut ed, a1, a, PlaceMode::Overwrite);
    ed.execute(C::Move {
        clip: vid,
        track: v1,
        start: 10,
    })
    .unwrap();
    assert_eq!(ed.sequence().clip(aid).unwrap().start, 10);
    ed.execute(C::Trim {
        clip: aid,
        edge: Edge::Tail,
        delta: -5,
        ripple: false,
    })
    .unwrap();
    assert_eq!(ed.sequence().clip(vid).unwrap().duration, 15);
    ed.execute(C::Razor { clip: vid, at: 15 }).unwrap();
    let (rv, ra) = (&ed.sequence().tracks[0].clips[1], &ed.sequence().tracks[3].clips[1]);
    assert!(rv.link.is_some() && rv.link == ra.link && rv.link != Some(link));
    ed.execute(C::Delete {
        clips: vec![vid],
        ripple: false,
    })
    .unwrap();
    assert_eq!(ed.sequence().tracks[3].clips.len(), 1);
}

#[test]
fn locked_tracks_reject_edits() {
    let (mut ed, v1) = editor();
    let a = place(&mut ed, v1, clip(0, 20, 0), PlaceMode::Overwrite);
    ed.execute(C::SetTrackFlags {
        track: v1,
        locked: Some(true),
        hidden: None,
        muted: None,
        solo: None,
        targeted: None,
    })
    .unwrap();
    assert!(matches!(
        ed.execute(C::Razor { clip: a, at: 5 }),
        Err(EditError::TrackLocked(_))
    ));
    assert!(matches!(
        ed.execute(C::Delete {
            clips: vec![a],
            ripple: false
        }),
        Err(EditError::TrackLocked(_))
    ));
    assert_eq!(ed.execute(C::RazorAll { at: 5 }), Err(EditError::NoOp));
}

#[test]
fn razor_tracks_only_cuts_listed_tracks() {
    let (mut ed, v1) = editor();
    let v2 = ed.sequence().tracks[1].id;
    place(&mut ed, v1, clip(0, 20, 0), PlaceMode::Overwrite);
    place(&mut ed, v2, clip(0, 20, 0), PlaceMode::Overwrite);
    ed.execute(C::RazorTracks {
        tracks: vec![v2],
        at: 8,
    })
    .unwrap();
    assert_eq!(layout(&ed, 0).len(), 1);
    assert_eq!(layout(&ed, 1), [(0, 8, 0), (8, 12, 8)]);
    ed.execute(C::RazorAll { at: 4 }).unwrap();
    assert_eq!(layout(&ed, 0).len(), 2);
    assert_eq!(layout(&ed, 1).len(), 3);
}

#[test]
fn undo_redo_restore_exact_state() {
    let (mut ed, v1) = editor();
    let a = place(&mut ed, v1, clip(0, 20, 0), PlaceMode::Overwrite);
    let snapshot = ed.sequence().clone();
    ed.execute(C::Razor { clip: a, at: 5 }).unwrap();
    let after = ed.sequence().clone();
    assert_eq!(ed.undo(), Some("Razor"));
    assert_eq!(ed.sequence(), &snapshot);
    assert_eq!(ed.redo(), Some("Razor"));
    assert_eq!(ed.sequence(), &after);
    ed.undo();
    ed.execute(C::AddTrack { kind: TrackKind::Audio }).unwrap();
    assert!(ed.redo_label().is_none(), "new edit clears redo");
    assert_eq!(ed.sequence().tracks.last().unwrap().name, "A3");
}

#[test]
fn targeting_is_exclusive_per_kind() {
    let (mut ed, _) = editor();
    let v2 = ed.sequence().tracks[1].id;
    ed.execute(C::SetTrackFlags {
        track: v2,
        locked: None,
        hidden: None,
        muted: None,
        solo: None,
        targeted: Some(true),
    })
    .unwrap();
    let targeted: Vec<_> = ed
        .sequence()
        .tracks
        .iter()
        .filter(|t| t.targeted)
        .map(|t| t.name.clone())
        .collect();
    assert_eq!(targeted, ["V2", "A1"], "audio targeting is independent");
}

#[test]
fn range_query_and_top_clip() {
    let (mut ed, v1) = editor();
    let v2 = ed.sequence().tracks[1].id;
    for i in 0..1000 {
        place(&mut ed, v1, clip(i * 10, 10, 0), PlaceMode::Overwrite);
    }
    let t = &ed.sequence().tracks[0];
    let vis = t.clips_in_range(4995, 5025);
    assert_eq!(
        vis.iter().map(|c| c.start).collect::<Vec<_>>(),
        [4990, 5000, 5010, 5020]
    );
    let top = place(&mut ed, v2, clip(100, 5, 0), PlaceMode::Overwrite);
    assert_eq!(ed.sequence().top_video_clip_at(102).unwrap().id, top);
    assert_eq!(ed.sequence().top_video_clip_at(105).unwrap().start, 100);
}

#[test]
fn commands_serialize() {
    let c = C::Trim {
        clip: ClipId::new(),
        edge: Edge::Head,
        delta: -3,
        ripple: true,
    };
    let json = serde_json::to_string(&c).unwrap();
    assert_eq!(serde_json::from_str::<C>(&json).unwrap(), c);
}

#[test]
fn place_many_is_one_undo_step() {
    let (mut ed, v1) = editor();
    let a1 = ed.sequence().tracks[3].id;
    let link = LinkId::new();
    let (mut v, mut a) = (clip(0, 10, 0), clip(0, 10, 0));
    v.link = Some(link);
    a.link = Some(link);
    ed.execute(C::PlaceMany {
        items: vec![(v1, v), (a1, a)],
        mode: PlaceMode::Insert,
    })
    .unwrap();
    assert_eq!(ed.sequence().tracks[3].clips.len(), 1);
    assert_eq!(ed.undo(), Some("Insert"));
    assert!(ed.sequence().tracks.iter().all(|t| t.clips.is_empty()));
    assert_eq!(
        ed.execute(C::PlaceMany {
            items: vec![],
            mode: PlaceMode::Insert
        }),
        Err(EditError::NoOp)
    );
}

#[test]
fn keyframes_follow_source_through_razor_and_undo() {
    use yarumi_timeline::Prop;
    let (mut ed, v1) = editor();
    let id = place(&mut ed, v1, clip(10, 40, 5), PlaceMode::Overwrite);
    ed.execute(C::SetAnimated {
        clip: id,
        prop: Prop::Opacity,
        frame: 10,
        on: true,
    })
    .unwrap();
    ed.execute(C::SetParam {
        clip: id,
        prop: Prop::Opacity,
        frame: 30,
        value: 0.0,
    })
    .unwrap();
    let at = |ed: &Editor, f: i64| {
        let seq = ed.sequence();
        let c = &seq.tracks[0].clips[seq.tracks[0].clips.partition_point(|c| c.end() <= f)];
        c.param(Prop::Opacity, f)
    };
    assert_eq!(at(&ed, 20), 50.0);
    ed.execute(C::Razor { clip: id, at: 20 }).unwrap();
    assert_eq!(ed.sequence().tracks[0].clips.len(), 2);
    assert_eq!(at(&ed, 25), 25.0, "right half keeps the same animation");
    assert_eq!(at(&ed, 15), 75.0);
    // Out-of-range values are clamped, and every change is one undo step.
    let right = ed.sequence().tracks[0].clips[1].id;
    ed.execute(C::SetParam {
        clip: right,
        prop: Prop::Opacity,
        frame: 30,
        value: 250.0,
    })
    .unwrap();
    assert_eq!(at(&ed, 30), 100.0);
    ed.undo();
    assert_eq!(at(&ed, 30), 0.0);
    assert_eq!(
        ed.execute(C::RemoveKey {
            clip: right,
            prop: Prop::Opacity,
            frame: 31
        }),
        Err(EditError::NoOp)
    );
}

#[test]
fn dissolve_window_respects_handles_and_razor() {
    let (mut ed, v1) = editor();
    // A: source 0..40 (60 frames of handle), B: source 4.. (only 4 frames of head handle).
    place(&mut ed, v1, clip(0, 40, 0), PlaceMode::Overwrite);
    let b = place(&mut ed, v1, clip(40, 40, 4), PlaceMode::Overwrite);
    ed.execute(C::SetDissolve {
        clips: vec![b],
        frames: 20,
    })
    .unwrap();
    let t = &ed.sequence().tracks[0];
    assert_eq!(t.dissolve(1), Some((36, 14)), "head side limited to B's 4-frame handle");
    assert_eq!(t.clips_at(35).len(), 1);
    let mid = t.clips_at(40);
    assert_eq!(mid.len(), 2);
    assert_eq!(mid[0].0.start, 0);
    assert!((mid[1].1 - 4.5 / 14.0).abs() < 1e-9);
    assert_eq!(t.clips_at(50).len(), 1);
    assert_eq!(
        ed.execute(C::SetDissolve {
            clips: vec![b],
            frames: 20
        }),
        Err(EditError::NoOp)
    );

    // Razoring B must not create a dissolve at the new cut; razoring A breaks adjacency only if A moves.
    ed.execute(C::Razor { clip: b, at: 60 }).unwrap();
    let t = &ed.sequence().tracks[0];
    assert_eq!(t.clips[2].dissolve_in, 0);
    assert_eq!(t.dissolve(1), Some((36, 14)));

    ed.undo();
    ed.undo();
    assert_eq!(ed.sequence().tracks[0].dissolve(1), None);
}

#[test]
fn dip_shows_one_clip_per_half_under_a_colour() {
    let (mut ed, v1) = editor();
    place(&mut ed, v1, clip(0, 40, 0), PlaceMode::Overwrite);
    let b = place(&mut ed, v1, clip(40, 40, 20), PlaceMode::Overwrite);
    ed.execute(C::SetTransition {
        clips: vec![b],
        kind: yarumi_timeline::Transition::DipToBlack,
        frames: 20,
    })
    .unwrap();
    let t = &ed.sequence().tracks[0];
    assert_eq!(t.dissolve(1), Some((30, 20)));
    // Frame 34: progress 4.5/20, outgoing clip only, black at 45%.
    let at = t.clips_at(34);
    assert_eq!((at.len(), at[0].0.start, at[0].1), (1, 0, 1.0));
    let (colour, k) = t.dip_at(34).unwrap();
    assert_eq!(colour, [0, 0, 0, 255]);
    assert!((k - 0.45).abs() < 1e-9);
    assert_eq!(t.clips_at(45)[0].0.start, 40);
    assert_eq!(t.dip_at(50), None);
    assert_eq!(ed.undo_label(), Some("Dip to Black"));

    // Unlike a cross dissolve, a dip needs no handles: B starting at source 0 still gets the full window.
    let (mut ed, v1) = editor();
    place(&mut ed, v1, clip(0, 40, 60), PlaceMode::Overwrite); // ends at its source's last frame
    let b = place(&mut ed, v1, clip(40, 40, 0), PlaceMode::Overwrite);
    ed.execute(C::SetDissolve {
        clips: vec![b],
        frames: 20,
    })
    .unwrap();
    assert_eq!(
        ed.sequence().tracks[0].dissolve(1),
        None,
        "no handles for a cross dissolve"
    );
    ed.execute(C::SetTransition {
        clips: vec![b],
        kind: yarumi_timeline::Transition::DipToWhite,
        frames: 20,
    })
    .unwrap();
    assert_eq!(ed.sequence().tracks[0].dissolve(1), Some((30, 20)));
}

#[test]
fn title_style_is_undoable_and_clamped() {
    let (mut ed, v1) = editor();
    let c = place(&mut ed, v1, clip(0, 40, 0), PlaceMode::Overwrite);
    let style = yarumi_timeline::TextStyle {
        size: 400.0,
        bold: true,
        align: yarumi_timeline::TextAlign::Left,
        ..Default::default()
    };
    ed.execute(C::SetTextStyle {
        clip: c,
        style: style.clone(),
    })
    .unwrap();
    let got = &ed.sequence().tracks[0].clips[0].style;
    assert_eq!(
        (got.size, got.bold, got.align),
        (50.0, true, yarumi_timeline::TextAlign::Left)
    );
    assert_eq!(
        ed.execute(C::SetTextStyle {
            clip: c,
            style: yarumi_timeline::TextStyle { size: 50.0, ..style }
        }),
        Err(EditError::NoOp)
    );
    ed.undo();
    assert!(ed.sequence().tracks[0].clips[0].style.is_default());
}

#[test]
fn chroma_key_is_clamped_undoable_and_round_trips() {
    let (mut ed, v1) = editor();
    let c = place(&mut ed, v1, clip(0, 40, 0), PlaceMode::Overwrite);
    let mut key = yarumi_timeline::ChromaKey::new(yarumi_timeline::ChromaKey::GREEN);
    key.tolerance = 250.0;
    key.spill = f32::NAN;
    ed.execute(C::SetKey {
        clips: vec![c],
        key: Some(key),
    })
    .unwrap();
    let got = ed.sequence().tracks[0].clips[0].key.unwrap();
    assert_eq!((got.tolerance, got.spill), (100.0, 0.0));
    let json = serde_json::to_string(&ed.sequence().tracks[0].clips[0]).unwrap();
    let back: Clip = serde_json::from_str(&json).unwrap();
    assert_eq!(back.key, Some(got));
    ed.undo();
    assert_eq!(ed.sequence().tracks[0].clips[0].key, None);
    assert_eq!(
        ed.execute(C::SetKey {
            clips: vec![c],
            key: None
        }),
        Err(EditError::NoOp)
    );
}

#[test]
fn track_eq_is_clamped_and_undoable() {
    let (mut ed, _) = editor();
    let a1 = ed
        .sequence()
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Audio)
        .unwrap()
        .id;
    ed.execute(C::SetTrackEq {
        track: a1,
        eq: [40.0, -3.5, f64::NAN],
    })
    .unwrap();
    let t = ed.sequence().tracks.iter().find(|t| t.id == a1).unwrap();
    assert_eq!(t.eq, [18.0, -3.5, 0.0]);
    assert_eq!(
        ed.execute(C::SetTrackEq {
            track: a1,
            eq: [18.0, -3.5, 0.0]
        }),
        Err(EditError::NoOp)
    );
    ed.undo();
    assert_eq!(ed.sequence().tracks.iter().find(|t| t.id == a1).unwrap().eq, [0.0; 3]);
}

#[test]
fn colour_wheels_map_channels_and_are_undoable() {
    use yarumi_timeline::{ColorWheels, Wheel};
    let id = ColorWheels::default();
    for v in [0.0, 0.2, 0.5, 1.0] {
        assert!((id.map(0, v) - v).abs() < 1e-6, "identity");
    }
    // Gain puck towards red (0°): red up, green and blue down by half as much.
    let warm = ColorWheels {
        gain: Wheel {
            x: 0.2,
            y: 0.0,
            master: 0.0,
        },
        ..id
    };
    assert!((warm.map(0, 0.5) - 0.6).abs() < 1e-5);
    assert!((warm.map(1, 0.5) - 0.45).abs() < 1e-5 && (warm.map(2, 0.5) - 0.45).abs() < 1e-5);
    // Lift raises blacks only; gamma keeps black and white and brightens mids for a positive master.
    let lift = ColorWheels {
        lift: Wheel {
            master: 0.4,
            ..Default::default()
        },
        ..id
    };
    assert!((lift.map(1, 0.0) - 0.1).abs() < 1e-6 && (lift.map(1, 1.0) - 1.0).abs() < 1e-6);
    let gamma = ColorWheels {
        gamma: Wheel {
            master: 0.5,
            ..Default::default()
        },
        ..id
    };
    assert_eq!((gamma.map(2, 0.0), gamma.map(2, 1.0)), (0.0, 1.0));
    assert!(gamma.map(2, 0.5) > 0.55);

    let (mut ed, v1) = editor();
    let c = place(&mut ed, v1, clip(0, 40, 0), PlaceMode::Overwrite);
    let wild = ColorWheels {
        lift: Wheel {
            x: 3.0,
            y: 4.0,
            master: 9.0,
        },
        ..id
    };
    ed.execute(C::SetWheels {
        clips: vec![c],
        wheels: wild,
    })
    .unwrap();
    let got = ed.sequence().tracks[0].clips[0].wheels.lift;
    assert!((got.x - 0.6).abs() < 1e-6 && (got.y - 0.8).abs() < 1e-6 && got.master == 1.0);
    ed.undo();
    assert!(ed.sequence().tracks[0].clips[0].wheels.is_identity());
}

#[test]
fn curves_interpolate_monotonically_and_are_cleaned_up() {
    use yarumi_timeline::Curves;
    let id = Curves::default();
    assert!((id.map(1, 0.37) - 0.37).abs() < 1e-6);
    // An S-curve: passes through its points, darker shadows, brighter highlights, never overshoots.
    let s = Curves {
        master: vec![[0.0, 0.0], [0.25, 0.15], [0.75, 0.85], [1.0, 1.0]],
        ..id.clone()
    };
    assert!((s.map(0, 0.25) - 0.15).abs() < 1e-5 && (s.map(2, 0.75) - 0.85).abs() < 1e-5);
    assert!((s.map(1, 0.5) - 0.5).abs() < 1e-4, "symmetric S keeps mid-grey");
    let mut last = 0.0;
    for i in 0..=100 {
        let y = s.map(0, i as f32 / 100.0);
        assert!(y >= last - 1e-6 && (0.0..=1.0).contains(&y), "monotone at {i}: {y}");
        last = y;
    }
    // Channel curves follow the master: a red curve that halves red, applied after the master.
    let red = Curves {
        r: vec![[0.0, 0.0], [1.0, 0.5]],
        ..s.clone()
    };
    assert!((red.map(0, 0.75) - 0.425).abs() < 1e-4 && (red.map(1, 0.75) - 0.85).abs() < 1e-5);

    // Cleaning: unsorted, out of range, missing ends, too close, identity collapses to empty.
    let messy = Curves {
        master: vec![[0.5, 2.0], [0.51, 0.1], [0.2, -1.0], [f32::NAN, 0.3]],
        ..id.clone()
    };
    let m = messy.clamped().master;
    assert_eq!(m.first().map(|p| p[0]), Some(0.0));
    assert_eq!(m.last().map(|p| p[0]), Some(1.0));
    assert!(
        m.windows(2).all(|w| w[1][0] - w[0][0] >= Curves::MIN_GAP - 1e-6),
        "{m:?}"
    );
    assert!(m.iter().flatten().all(|v| (0.0..=1.0).contains(v)));
    let ident = Curves {
        g: vec![[0.0, 0.0], [1.0, 1.0]],
        ..id.clone()
    };
    assert!(ident.clamped().g.is_empty());

    let (mut ed, v1) = editor();
    let c = place(&mut ed, v1, clip(0, 40, 0), PlaceMode::Overwrite);
    ed.execute(C::SetCurves {
        clips: vec![c],
        curves: s.clone(),
    })
    .unwrap();
    assert_eq!(ed.sequence().tracks[0].clips[0].curves, s);
    ed.undo();
    assert!(ed.sequence().tracks[0].clips[0].curves.is_identity());
}

#[test]
fn track_compressor_and_limiter_are_clamped_and_undoable() {
    use yarumi_timeline::Compressor;
    let (mut ed, _) = editor();
    let a1 = ed
        .sequence()
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Audio)
        .unwrap()
        .id;
    let comp = Compressor {
        threshold_db: -90.0,
        ratio: 50.0,
        attack_ms: f64::NAN,
        release_ms: 1.0,
        makeup_db: 6.0,
    };
    ed.execute(C::SetTrackComp { track: a1, comp }).unwrap();
    let t = ed.sequence().tracks.iter().find(|t| t.id == a1).unwrap();
    assert_eq!(
        t.comp,
        Compressor {
            threshold_db: -60.0,
            ratio: 20.0,
            attack_ms: 10.0,
            release_ms: 10.0,
            makeup_db: 6.0
        }
    );
    assert_eq!(ed.execute(C::SetTrackComp { track: a1, comp }), Err(EditError::NoOp));
    ed.execute(C::SetLimiter { on: true }).unwrap();
    assert!(ed.sequence().limiter);
    assert_eq!(ed.execute(C::SetLimiter { on: true }), Err(EditError::NoOp));
    ed.undo();
    ed.undo();
    assert!(!ed.sequence().limiter);
    assert!(ed.sequence().tracks.iter().find(|t| t.id == a1).unwrap().comp.is_off());
}

#[test]
fn buses_route_tracks_and_removal_returns_them_to_the_master() {
    let (mut ed, v1) = editor();
    let a1 = ed
        .sequence()
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Audio)
        .unwrap()
        .id;
    ed.execute(C::AddBus).unwrap();
    ed.execute(C::AddBus).unwrap();
    let names: Vec<_> = ed.sequence().buses.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names, ["Bus 1", "Bus 2"]);
    let bus = ed.sequence().buses[0].clone();
    // Only audio tracks and existing buses can be routed.
    assert_eq!(
        ed.execute(C::SetTrackBus {
            track: v1,
            bus: Some(bus.id)
        }),
        Err(EditError::NoOp)
    );
    assert_eq!(
        ed.execute(C::SetTrackBus {
            track: a1,
            bus: Some(TrackId::new())
        }),
        Err(EditError::TrackNotFound)
    );
    ed.execute(C::SetTrackBus {
        track: a1,
        bus: Some(bus.id),
    })
    .unwrap();
    let mut louder = bus.clone();
    louder.volume = 40.0;
    louder.muted = true;
    ed.execute(C::SetBus { bus: louder }).unwrap();
    assert_eq!(ed.sequence().buses[0].volume, 12.0);
    assert!(ed.sequence().buses[0].muted);
    // An aux send needs an existing bus; its level is clamped; removing the bus drops it.
    assert_eq!(
        ed.execute(C::SetTrackSend {
            track: a1,
            send: Some(yarumi_timeline::AuxSend {
                bus: TrackId::new(),
                level: 0.0
            })
        }),
        Err(EditError::TrackNotFound)
    );
    ed.execute(C::SetTrackSend {
        track: a1,
        send: Some(yarumi_timeline::AuxSend {
            bus: bus.id,
            level: 50.0,
        }),
    })
    .unwrap();
    assert_eq!(
        ed.sequence()
            .tracks
            .iter()
            .find(|t| t.id == a1)
            .unwrap()
            .send
            .unwrap()
            .level,
        12.0
    );
    ed.execute(C::RemoveBus { bus: bus.id }).unwrap();
    assert_eq!(ed.sequence().tracks.iter().find(|t| t.id == a1).unwrap().send, None);
    ed.undo();
    ed.undo();
    ed.execute(C::RemoveBus { bus: bus.id }).unwrap();
    assert_eq!(ed.sequence().buses.len(), 1);
    assert_eq!(ed.sequence().tracks.iter().find(|t| t.id == a1).unwrap().bus, None);
    ed.execute(C::AddBus).unwrap();
    assert_eq!(ed.sequence().buses[1].name, "Bus 1", "freed names are reused");
    ed.undo();
    ed.undo();
    assert_eq!(
        ed.sequence().tracks.iter().find(|t| t.id == a1).unwrap().bus,
        Some(bus.id)
    );
}

#[test]
fn several_masks_keep_their_own_keyframes() {
    use yarumi_timeline::{Mask, MaskOp, MaskShape, Prop};
    let (mut ed, v1) = editor();
    let id = place(&mut ed, v1, clip(10, 50, 5), PlaceMode::Overwrite);
    let at = |x| Mask {
        x,
        ..Mask::new(MaskShape::Ellipse)
    };
    let mut run = |c| ed.execute(c).map(|_| ed.sequence().clone());
    let xs = |s: &yarumi_timeline::Sequence, frame| -> Vec<(MaskOp, f32)> {
        let masks = s.masks_at(&s.tracks[0].clips[0], frame);
        masks.into_iter().map(|(op, m)| (op, m.x)).collect()
    };
    let add = |x, op| C::AddMask {
        clip: id,
        mask: at(x),
        op,
    };
    let set = |frame, value| C::SetParam {
        clip: id,
        prop: Prop::MaskX,
        frame,
        value,
    };
    run(add(10.0, MaskOp::Add)).unwrap();
    run(add(20.0, MaskOp::Subtract)).unwrap();
    // The second mask moves from 20 to 40.
    run(C::SetAnimated {
        clip: id,
        prop: Prop::MaskX,
        frame: 20,
        on: true,
    })
    .unwrap();
    run(set(40, 40.0)).unwrap();
    run(add(30.0, MaskOp::Intersect)).unwrap();
    let all = [(MaskOp::Add, 10.0), (MaskOp::Subtract, 30.0), (MaskOp::Intersect, 30.0)];
    let s = run(C::EditMask {
        clip: id,
        index: 0,
        op: MaskOp::Add,
    })
    .unwrap();
    assert_eq!(xs(&s, 30), all, "choosing a mask changes nothing in the picture");
    assert_eq!(s.tracks[0].clips[0].mask.unwrap().x, 10.0);
    let s = run(set(30, 15.0)).unwrap();
    assert_eq!(xs(&s, 40)[..2], [(MaskOp::Add, 15.0), (MaskOp::Subtract, 40.0)]);
    let text = serde_json::to_string(&s).unwrap();
    let read: yarumi_timeline::Sequence = serde_json::from_str(&text).unwrap();
    assert_eq!(read.tracks[0].clips[0].masks, s.tracks[0].clips[0].masks);
    assert_eq!(xs(&read, 30), xs(&s, 30));

    // A formula elsewhere reads the first mask whichever is being edited, and keys follow a new speed.
    let mut c = s.tracks[0].clips[0].clone();
    c.edit_mask(1);
    assert_eq!(s.eval_expr(&c, Prop::PosX, "this.mask_x", 30), Ok(15.0));
    c.set_speed(2.0);
    c.edit_mask(2);
    assert_eq!(xs(&with(&s, c), 10 + (30 - 10) / 2)[1].1.round(), 30.0);

    let none = || C::SetMask {
        clips: vec![id],
        mask: None,
    };
    run(C::EditMask {
        clip: id,
        index: 1,
        op: MaskOp::Subtract,
    })
    .unwrap();
    assert_eq!(
        xs(&run(none()).unwrap(), 30),
        [(MaskOp::Add, 15.0), (MaskOp::Intersect, 30.0)]
    );
    run(none()).unwrap();
    assert_eq!(xs(&run(none()).unwrap(), 30), []);
}

/// The sequence with its first clip replaced.
fn with(s: &yarumi_timeline::Sequence, c: Clip) -> yarumi_timeline::Sequence {
    let mut s = s.clone();
    s.tracks[0].clips[0] = c;
    s
}

#[test]
fn mask_values_keyframe_and_fall_back_to_the_constant() {
    use yarumi_timeline::{Mask, MaskShape, Prop};
    let (mut ed, v1) = editor();
    let id = place(&mut ed, v1, clip(10, 50, 5), PlaceMode::Overwrite);
    ed.execute(C::SetMask {
        clips: vec![id],
        mask: Some(Mask::new(MaskShape::Rectangle)),
    })
    .unwrap();
    let get = |ed: &Editor| ed.sequence().tracks[0].clips[0].clone();
    // Not keyframed: the value lives in the mask itself.
    ed.execute(C::SetParam {
        clip: id,
        prop: Prop::MaskX,
        frame: 20,
        value: 30.0,
    })
    .unwrap();
    assert_eq!(get(&ed).mask.unwrap().x, 30.0);
    assert_eq!(get(&ed).param(Prop::MaskX, 40), 30.0);
    // Keyframed from 30 at frame 20 to 70 at frame 40 (source frames 15 and 35).
    ed.execute(C::SetAnimated {
        clip: id,
        prop: Prop::MaskX,
        frame: 20,
        on: true,
    })
    .unwrap();
    ed.execute(C::SetParam {
        clip: id,
        prop: Prop::MaskX,
        frame: 40,
        value: 70.0,
    })
    .unwrap();
    let c = get(&ed);
    assert_eq!(c.param(Prop::MaskX, 30), 50.0);
    assert_eq!(c.mask_at(c.source_frame(30)).unwrap().x, 50.0);
    assert_eq!(
        c.mask_at(c.source_frame(40)).unwrap().y,
        50.0,
        "other values stay constant"
    );
    // Turning keyframes off keeps the value at that frame as the mask's constant.
    ed.execute(C::SetAnimated {
        clip: id,
        prop: Prop::MaskX,
        frame: 40,
        on: false,
    })
    .unwrap();
    assert_eq!(get(&ed).mask.unwrap().x, 70.0);
    assert!(!get(&ed).params.mask_x.animated());
    // Constant mask parameters are not written to the project file.
    assert!(!serde_json::to_string(&get(&ed).params).unwrap().contains("mask_x"));
}

#[test]
fn speed_retimes_the_same_media_and_needs_room_to_slow_down() {
    use yarumi_timeline::Prop;
    let (mut ed, v1) = editor();
    let id = place(&mut ed, v1, clip(0, 40, 20), PlaceMode::Overwrite);
    ed.execute(C::SetAnimated {
        clip: id,
        prop: Prop::Opacity,
        frame: 30,
        on: true,
    })
    .unwrap();
    let get = |ed: &Editor| ed.sequence().tracks[0].clips[0].clone();
    let media = |c: &Clip| (c.media_frame(c.start), c.media_frame(c.end()));
    assert_eq!(media(&get(&ed)), (20.0, 60.0));
    // Double speed: half as long, same media range; source length and keys rescaled.
    ed.execute(C::SetSpeed { clip: id, speed: 2.0 }).unwrap();
    let c = get(&ed);
    assert_eq!((c.duration, c.source_in, c.source_len), (20, 10, Some(50)));
    assert_eq!(media(&c), (20.0, 60.0));
    assert_eq!(c.params.opacity.keys[0].frame, 25);
    // Edits still work in retimed frames: a tail trim stays inside the (rescaled) source.
    assert!(
        ed.execute(C::Trim {
            clip: id,
            edge: Edge::Tail,
            delta: 100,
            ripple: false
        })
        .is_ok()
    );
    assert_eq!(get(&ed).end(), 40);
    // Half speed would make it 160 frames long: fine on an empty track, refused next to another clip.
    place(&mut ed, v1, clip(100, 10, 0), PlaceMode::Overwrite);
    assert!(matches!(
        ed.execute(C::SetSpeed { clip: id, speed: 0.5 }),
        Err(EditError::InvalidClip(_))
    ));
    assert!(ed.execute(C::SetSpeed { clip: id, speed: 20.0 }).is_err());
    // Undo the place, the trim and the speed change.
    for _ in 0..3 {
        ed.undo();
    }
    assert_eq!((get(&ed).speed, get(&ed).duration), (1.0, 40));
}

#[test]
fn lift_leaves_a_gap_and_extract_closes_it_on_unlocked_tracks() {
    let (mut ed, v1) = editor();
    let v2 = ed.sequence().tracks[1].id;
    place(&mut ed, v1, clip(0, 50, 0), PlaceMode::Overwrite);
    place(&mut ed, v1, clip(50, 30, 0), PlaceMode::Overwrite);
    place(&mut ed, v2, clip(20, 40, 0), PlaceMode::Overwrite);
    assert_eq!(ed.execute(C::LiftRange { ripple: false }), Err(EditError::NoRange));
    ed.execute(C::SetInOut {
        in_point: Some(40),
        out_point: Some(60),
    })
    .unwrap();
    ed.execute(C::LiftRange { ripple: false }).unwrap();
    assert_eq!(layout(&ed, 0), [(0, 40, 0), (60, 20, 10)]);
    assert_eq!(layout(&ed, 1), [(20, 20, 0)]);
    ed.undo();
    // Extract with V2 locked: V1 closes up, V2 is untouched; the points are cleared.
    ed.execute(C::SetTrackFlags {
        track: v2,
        locked: Some(true),
        hidden: None,
        muted: None,
        solo: None,
        targeted: None,
    })
    .unwrap();
    ed.execute(C::LiftRange { ripple: true }).unwrap();
    assert_eq!(layout(&ed, 0), [(0, 40, 0), (40, 20, 10)]);
    assert_eq!(layout(&ed, 1), [(20, 40, 0)]);
    assert_eq!((ed.sequence().in_point, ed.sequence().out_point), (None, None));
}

#[test]
fn keyframes_move_keeping_value_and_refuse_collisions() {
    use yarumi_timeline::Prop;
    let (mut ed, v1) = editor();
    let clip = Clip::new(AssetId::new(), "c", 0, 100, None);
    let id = clip.id;
    ed.execute(C::Place {
        track: v1,
        clip,
        mode: yarumi_timeline::PlaceMode::Overwrite,
    })
    .unwrap();
    ed.execute(C::SetAnimated {
        clip: id,
        prop: Prop::Opacity,
        frame: 10,
        on: true,
    })
    .unwrap();
    ed.execute(C::SetParam {
        clip: id,
        prop: Prop::Opacity,
        frame: 50,
        value: 0.0,
    })
    .unwrap();
    ed.execute(C::SetParam {
        clip: id,
        prop: Prop::Opacity,
        frame: 10,
        value: 40.0,
    })
    .unwrap();
    let mv = |from, to| C::MoveKey {
        clip: id,
        prop: Prop::Opacity,
        from,
        to,
    };
    assert_eq!(ed.execute(mv(10, 50)), Err(EditError::NoOp), "a key already sits there");
    assert_eq!(ed.execute(mv(11, 20)), Err(EditError::NoOp), "no key at 11");
    // Past the clip end: clamped to its last frame, and reordered after the key at 50.
    ed.execute(mv(10, 500)).unwrap();
    let c = ed.sequence().clip(id).unwrap();
    let frames: Vec<_> = c.params.opacity.keys.iter().map(|k| (k.frame, k.value)).collect();
    assert_eq!(frames, [(50, 0.0), (99, 40.0)]);
    ed.undo();
    assert_eq!(ed.sequence().clip(id).unwrap().params.opacity.keys[0].frame, 10);
}

#[test]
fn sequence_size_changes_are_validated_and_undoable() {
    let (mut ed, _) = editor();
    let size = |w, h| C::SetFormat {
        rate: FrameRate::fps(25),
        width: w,
        height: h,
    };
    assert!(
        matches!(ed.execute(size(1281, 720)), Err(EditError::Invalid(_))),
        "odd width"
    );
    assert!(
        matches!(ed.execute(size(8, 720)), Err(EditError::Invalid(_))),
        "too small"
    );
    assert_eq!(ed.execute(size(1920, 1080)), Err(EditError::NoOp));
    ed.execute(size(1080, 1920)).unwrap();
    assert_eq!((ed.sequence().width, ed.sequence().height), (1080, 1920));
    ed.undo();
    assert_eq!((ed.sequence().width, ed.sequence().height), (1920, 1080));
}

#[test]
fn another_frame_rate_keeps_everything_in_its_place() {
    use yarumi_timeline::Prop;
    let (mut ed, v1) = editor();
    let mut a = clip(10, 40, 20);
    (a.fade_in, a.fade_out) = (5, 10);
    a.params.opacity.set_animated(20, true);
    a.params.opacity.set(45, 30.0);
    let mut b = clip(50, 25, 75);
    b.dissolve_in = 10;
    let (a, b) = (
        place(&mut ed, v1, a, PlaceMode::Overwrite),
        place(&mut ed, v1, b, PlaceMode::Overwrite),
    );
    ed.execute(C::AddMarker {
        frame: 25,
        name: "one second".into(),
    })
    .unwrap();
    let was = ed.sequence().clone();
    let to = |rate| C::SetFormat {
        rate,
        width: 1920,
        height: 1080,
    };
    ed.execute(to(FrameRate::fps(50))).unwrap();
    let s = ed.sequence();
    let (ca, cb) = (s.clip(a).unwrap(), s.clip(b).unwrap());
    assert_eq!(
        (ca.start, ca.duration, ca.source_in, ca.source_len),
        (20, 80, 40, Some(200))
    );
    assert_eq!((ca.fade_in, ca.fade_out, cb.dissolve_in), (10, 20, 20));
    let keys: Vec<i64> = ca.params.opacity.keys.iter().map(|k| k.frame).collect();
    assert_eq!((keys, s.markers[0].frame), (vec![40, 90], 50));
    assert_eq!(s.param(ca, Prop::Opacity, 70), 30.0);
    ed.execute(to(FrameRate::fps(25))).unwrap();
    assert_eq!(*ed.sequence(), was, "there and back");
    ed.undo();
    ed.undo();
    assert_eq!(*ed.sequence(), was);

    // Many short clips and rates that do not divide: never invalid, never far away, and touching clips still touch.
    for rate in [
        FrameRate::ntsc(24),
        FrameRate::fps(24),
        FrameRate::ntsc(30),
        FrameRate::fps(60),
        FrameRate::fps(7),
    ] {
        let mut s = Sequence::new("s", FrameRate::fps(30), 1920, 1080);
        let mut at = 0;
        for i in 0..200 {
            let mut c = clip(at, 4 + i % 13, 0);
            c.source_len = Some(c.duration + i % 3);
            c.source_in = i % 3;
            at = c.end();
            s.tracks[0].clips.push(c);
        }
        let old: Vec<f64> = s.tracks[0].clips.iter().map(|c| c.start as f64 / 30.0).collect();
        s.change_rate(rate);
        assert_eq!(s.validate(), Ok(()));
        let fps = rate.to_f64();
        for (c, was) in s.tracks[0].clips.iter().zip(old) {
            assert!(
                (c.start as f64 / fps - was).abs() <= 1.0 / fps,
                "{fps}: {} for {was}",
                c.start
            );
        }
        assert!(s.tracks[0].clips.windows(2).all(|w| w[0].end() == w[1].start), "{fps}");
    }
    // More clips than there are frames for.
    let mut s = Sequence::new("s", FrameRate::fps(60), 1920, 1080);
    s.tracks[0].clips = (0..50).map(|i| clip(i, 1, i)).collect();
    s.change_rate(FrameRate::fps(24));
    assert_eq!((s.validate(), s.tracks[0].clips.len()), (Ok(()), 50));
}

#[test]
fn reversing_mirrors_the_source_range_and_keeps_keys_in_place() {
    use yarumi_timeline::Prop;
    let (mut ed, v1) = editor();
    // 100-frame source, frames 20..60 used.
    let c = clip(0, 40, 20);
    let id = c.id;
    ed.execute(C::Place {
        track: v1,
        clip: c,
        mode: PlaceMode::Overwrite,
    })
    .unwrap();
    ed.execute(C::SetAnimated {
        clip: id,
        prop: Prop::Opacity,
        frame: 10,
        on: true,
    })
    .unwrap();
    ed.execute(C::SetReversed { clip: id, on: true }).unwrap();
    let c = ed.sequence().clip(id).unwrap().clone();
    assert!(c.reversed);
    // The first frame shown is the last used one (59), the last shown the first (20).
    assert_eq!((c.play_frame(0), c.play_frame(39)), (59, 20));
    assert_eq!(
        c.params.opacity.keys[0].frame - c.source_in,
        10,
        "key stays 10 frames into the clip"
    );
    // Trimming the head drops what was shown at the head.
    ed.execute(C::Trim {
        clip: id,
        edge: Edge::Head,
        delta: 5,
        ripple: false,
    })
    .unwrap();
    assert_eq!(ed.sequence().clip(id).unwrap().play_frame(5), 54);
    assert_eq!(ed.execute(C::SetReversed { clip: id, on: true }), Err(EditError::NoOp));
    ed.undo();
    ed.undo();
    assert!(!ed.sequence().clip(id).unwrap().reversed);
    // Unbounded clips have no end to play back from.
    let still = Clip::new(AssetId::new(), "still", 50, 10, None);
    let sid = still.id;
    ed.execute(C::Place {
        track: v1,
        clip: still,
        mode: PlaceMode::Overwrite,
    })
    .unwrap();
    assert!(matches!(
        ed.execute(C::SetReversed { clip: sid, on: true }),
        Err(EditError::InvalidClip(_))
    ));
}

#[test]
fn roll_and_slide_follow_linked_partners() {
    let (mut ed, v1) = editor();
    let a1 = ed.sequence().tracks[3].id;
    let mut first = None;
    let mut mid = None;
    for (start, src) in [(0, 0), (20, 5), (40, 5)] {
        let link = LinkId::new();
        let (mut v, mut a) = (clip(start, 20, src), clip(start, 20, src));
        v.link = Some(link);
        a.link = Some(link);
        if start == 0 {
            first = Some(v.id);
        } else if start == 20 {
            mid = Some(a.id);
        }
        place(&mut ed, v1, v, PlaceMode::Overwrite);
        place(&mut ed, a1, a, PlaceMode::Overwrite);
    }
    ed.execute(C::Roll {
        clip: first.unwrap(),
        delta: -3,
    })
    .unwrap();
    let both = |ed: &Editor| (layout(ed, 0), layout(ed, 3));
    let (v, a) = both(&ed);
    assert_eq!(v, a);
    assert_eq!(v[..2], [(0, 17, 0), (17, 23, 2)]);
    // Slide the middle pair via its audio clip; the video follows.
    ed.execute(C::Slide {
        clip: mid.unwrap(),
        delta: 2,
    })
    .unwrap();
    let (v, a) = both(&ed);
    assert_eq!(v, a);
    assert_eq!(v, [(0, 19, 0), (19, 23, 2), (42, 18, 7)]);
}

#[test]
fn speed_ramps_walk_the_media_and_follow_linked_partners() {
    use yarumi_timeline::Prop;
    let (mut ed, v1) = editor();
    let a1 = ed.sequence().tracks[3].id;
    let link = LinkId::new();
    let (mut v, mut a) = (clip(0, 40, 10), clip(0, 40, 10));
    v.link = Some(link);
    a.link = Some(link);
    let (vid, aid) = (v.id, a.id);
    place(&mut ed, v1, v, PlaceMode::Overwrite);
    place(&mut ed, a1, a, PlaceMode::Overwrite);
    let get = |ed: &Editor, id| ed.sequence().clip(id).unwrap().clone();
    assert!(!get(&ed, vid).ramped());
    // Constant 200 %: twice as far into the media each frame, same clip length.
    ed.execute(C::SetParam {
        clip: vid,
        prop: Prop::Ramp,
        frame: 0,
        value: 200.0,
    })
    .unwrap();
    let c = get(&ed, vid);
    assert_eq!((c.duration, c.media_frame(0), c.media_frame(10)), (40, 10.0, 30.0));
    // 10 + 39 × 2: still inside the 100-frame source.
    assert_eq!(c.media_frame(39), 88.0);
    assert_eq!(get(&ed, aid).params.ramp, c.params.ramp, "audio partner takes the ramp");
    // Keyframed 100 % → 300 % over frames 0..10: positions are the running sum of the multiplier.
    for (frame, value) in [(0, 100.0), (10, 300.0)] {
        ed.execute(C::SetAnimated {
            clip: vid,
            prop: Prop::Ramp,
            frame,
            on: true,
        })
        .ok();
        ed.execute(C::SetParam {
            clip: vid,
            prop: Prop::Ramp,
            frame,
            value,
        })
        .unwrap();
    }
    let c = get(&ed, vid);
    // Sum of 1.0, 1.2, … 2.8 over the first 10 frames = 19.
    assert!((c.media_frame(10) - 29.0).abs() < 1e-9, "{}", c.media_frame(10));
    assert!((c.media_frame(12) - 35.0).abs() < 1e-9);
    assert_eq!(get(&ed, aid).params.ramp.keys.len(), 2);
    // Out of range values clamp to 10–1000 %.
    ed.execute(C::SetParam {
        clip: aid,
        prop: Prop::Ramp,
        frame: 20,
        value: 5000.0,
    })
    .unwrap();
    assert_eq!(get(&ed, vid).params.ramp.at(30), 1000.0);
    // The default ramp is not written to the project file.
    let json = serde_json::to_string(&Clip::new(AssetId::new(), "c", 0, 5, Some(5))).unwrap();
    assert!(!json.contains("ramp"));
}

#[test]
fn switching_angle_cuts_at_the_playhead_in_one_undo_step() {
    let (mut e, v1) = editor();
    let mut c = Clip::new(AssetId::new(), "multicam", 0, 100, Some(100));
    c.angle = Some(0);
    let id = c.id;
    e.execute(C::Place {
        track: v1,
        clip: c,
        mode: PlaceMode::Overwrite,
    })
    .unwrap();
    e.execute(C::SetAngle {
        clip: id,
        at: 40,
        angle: Some(2),
    })
    .unwrap();
    let angles: Vec<(i64, Option<u8>)> = e.sequence().tracks[0]
        .clips
        .iter()
        .map(|c| (c.start, c.angle))
        .collect();
    assert_eq!(angles, [(0, Some(0)), (40, Some(2))]);
    assert_eq!(e.sequence().tracks[0].clips[1].source_in, 40);
    // At the clip's own start: no cut, just the angle.
    e.execute(C::SetAngle {
        clip: id,
        at: 0,
        angle: Some(1),
    })
    .unwrap();
    assert_eq!(e.sequence().tracks[0].clips[0].angle, Some(1));
    assert!(
        e.execute(C::SetAngle {
            clip: id,
            at: 0,
            angle: Some(1)
        })
        .is_err(),
        "no-op"
    );
    e.undo();
    e.undo();
    assert_eq!(e.sequence().tracks[0].clips.len(), 1);
    assert_eq!(e.sequence().tracks[0].clips[0].angle, Some(0));
}

/// A linked pair and a lone clip on V1/A1, V2.
fn three() -> (Editor, [ClipId; 3]) {
    let mut e = Editor::new(Sequence::new("S", FrameRate::fps(25), 1920, 1080));
    let t: Vec<_> = e.sequence().tracks.iter().map(|t| t.id).collect();
    let clip = |start| Clip::new(AssetId::new(), "c", start, 50, Some(200));
    let (mut v, mut a, lone) = (clip(0), clip(0), clip(100));
    let link = yarumi_timeline::LinkId::new();
    (v.link, a.link) = (Some(link), Some(link));
    let ids = [v.id, a.id, lone.id];
    e.execute(C::PlaceMany {
        items: vec![(t[0], v), (t[3], a), (t[1], lone)],
        mode: PlaceMode::Overwrite,
    })
    .unwrap();
    (e, ids)
}

#[test]
fn many_clips_move_as_one_step_and_all_or_nothing() {
    let (mut e, ids) = three();
    let t: Vec<_> = e.sequence().tracks.iter().map(|t| t.id).collect();
    let before = e.sequence().clone();
    let to = vec![(ids[0], t[1], 30), (ids[1], t[3], 30), (ids[2], t[2], 130)];
    let cmd = C::MoveMany {
        to,
        mode: PlaceMode::Overwrite,
    };
    let shown = e.preview(&cmd).unwrap();
    assert_eq!(e.sequence(), &before, "a preview changes nothing");
    e.execute(cmd).unwrap();
    assert_eq!(e.sequence(), &shown, "the preview is what the edit does");
    let at = |e: &Editor, id| {
        let (ti, ci) = e.sequence().find_clip(id).unwrap();
        (ti, e.sequence().tracks[ti].clips[ci].start)
    };
    assert_eq!(ids.map(|id| at(&e, id)), [(1, 30), (3, 30), (2, 130)]);
    e.undo();
    assert_eq!(e.sequence(), &before, "one undo step");

    // A clip that cannot go where it should keeps the others back too.
    let wrong = C::MoveMany {
        to: vec![(ids[2], t[2], 0), (ids[1], t[0], 0)],
        mode: PlaceMode::Overwrite,
    };
    assert!(e.execute(wrong).is_err());
    assert_eq!(e.sequence(), &before);
}

#[test]
fn an_insert_pushes_and_loses_nothing() {
    let (mut e, ids) = three();
    let t: Vec<_> = e.sequence().tracks.iter().map(|t| t.id).collect();
    // The lone clip lands in the middle of the pair's picture, which is split and pushed.
    e.execute(C::MoveMany {
        to: vec![(ids[2], t[0], 20)],
        mode: PlaceMode::Insert,
    })
    .unwrap();
    let v1: Vec<_> = e.sequence().tracks[0]
        .clips
        .iter()
        .map(|c| (c.start, c.end()))
        .collect();
    assert_eq!(v1, [(0, 20), (20, 70), (70, 100)]);

    // Two clips with a gap between them open one gap for both.
    let (mut e, _) = three();
    let new = |start| Clip::new(AssetId::new(), "n", start, 10, Some(10));
    e.execute(C::PlaceMany {
        items: vec![(t[0], new(0)), (t[0], new(30))]
            .into_iter()
            .map(|(_, c)| (e.sequence().tracks[0].id, c))
            .collect(),
        mode: PlaceMode::Insert,
    })
    .unwrap();
    let v1: Vec<_> = e.sequence().tracks[0]
        .clips
        .iter()
        .map(|c| (c.start, c.end()))
        .collect();
    assert_eq!(v1, [(0, 10), (30, 40), (40, 90)]);
}

#[test]
fn links_groups_and_sound_of_clips() {
    let (mut e, ids) = three();
    assert_eq!(e.sequence().together(ids[0]).len(), 2);
    let run = |e: &mut Editor, c| e.execute(c).unwrap();
    run(
        &mut e,
        C::SetGroup {
            clips: vec![ids[0], ids[2]],
            group: Some(yarumi_timeline::LinkId::new()),
        },
    );
    assert_eq!(
        e.sequence().together(ids[2]).len(),
        3,
        "the group brings its linked sound"
    );
    run(
        &mut e,
        C::SetGroup {
            clips: vec![ids[1]],
            group: None,
        },
    );
    assert_eq!(e.sequence().together(ids[2]), [ids[2]]);
    run(
        &mut e,
        C::SetLink {
            clips: vec![ids[0]],
            link: None,
        },
    );
    assert_eq!(e.sequence().link_group(ids[1]), [ids[1]], "both halves are free");

    let sound = |clips, change| C::SetClipSound { clips, change };
    let fades = yarumi_timeline::SoundChange {
        gain: Some(-6.0),
        fade_in: Some(40),
        fade_out: Some(40),
        ..Default::default()
    };
    run(&mut e, sound(vec![ids[1]], fades));
    let c = e.sequence().clip(ids[1]).unwrap().clone();
    assert_eq!((c.gain, c.fade_in, c.fade_out), (-6.0, 40, 10), "fades do not overlap");
    assert_eq!(
        (c.fade_at(0), c.fade_at(20), c.fade_at(45), c.fade_at(50)),
        (0.0, 0.5, 0.5, 0.0)
    );
    // Cut in two, each half keeps the fade at its own outer end.
    run(&mut e, C::Razor { clip: ids[1], at: 45 });
    let halves: Vec<_> = e.sequence().tracks[3]
        .clips
        .iter()
        .map(|c| (c.fade_in, c.fade_out))
        .collect();
    assert_eq!(halves, [(40, 0), (0, 10)]);
    // Old projects have none of this, and unchanged clips are written as before.
    let json = serde_json::to_string(e.sequence().clip(ids[0]).unwrap()).unwrap();
    assert!(
        !json.contains("fade") && !json.contains("gain") && !json.contains("group"),
        "{json}"
    );
}
