//! Movement as a table other programs can read: where layers, cameras and tracked points are in every frame.

use crate::space::{Camera, base_size};
use std::fmt::Write;
use yarumi_project::{AssetSource, Project};
use yarumi_timeline::{Prop, Sequence, TrackKind};

/// What moves in `seq` as CSV: one number a line, worked out for each frame, with parents, ties and formulas applied.
/// Positions are pixels from the middle of the frame, y down, depth away from the viewer; turns are degrees, clockwise.
/// `None` when nothing moves.
pub fn motion_table(project: &Project, seq: &Sequence) -> Option<String> {
    let mut out = String::from("frame,seconds,layer,value,number\n");
    let empty = out.len();
    let tracks = seq.tracks.iter().filter(|t| t.kind == TrackKind::Video && !t.hidden);
    for c in tracks.flat_map(|t| &t.clips).filter(|c| c.enabled) {
        let source = project.asset(c.asset).map(|a| &a.source);
        let camera = matches!(source, Some(AssetSource::Camera {}));
        let light = matches!(source, Some(AssetSource::Light { .. }));
        let own: Vec<Prop> = Prop::all()
            .filter(|p| {
                let v = c.params.get(*p);
                v.animated() || v.expr.is_some()
            })
            .collect();
        let placed = |p: &Prop| Prop::TRANSFORM_3D.contains(p) || matches!(p, Prop::AnchorX | Prop::AnchorY);
        let layer = &c.layer;
        // Others may move it too: a reaching layer turns its parents.
        let moves = own.iter().any(placed)
            || layer.parent.is_some()
            || layer.tie.is_some()
            || (c.start..c.end()).any(|f| seq.placement(c, f) != seq.placement(c, c.start));
        let base = base_size(project, seq, c);
        let base = (base.0 as f64, base.1 as f64);
        for f in c.start..c.end() {
            let start = format!(
                "{f},{:.6},\"{}\",",
                seq.rate.frame_to_seconds(f).to_f64(),
                c.name.replace('"', "\"\"")
            );
            let mut line = |value: &str, number: f64| {
                // Rounding must not leave a "-0.0000".
                let number = (number * 1e4).round() / 1e4 + 0.0;
                let _ = writeln!(out, "{start}\"{}\",{number:.4}", value.replace('"', "\"\""));
            };
            let mut place = |at: [f64; 3], [tilt, turn, roll]: [f64; 3]| {
                for (p, v) in [
                    (Prop::PosX, at[0]),
                    (Prop::PosY, at[1]),
                    (Prop::PosZ, at[2]),
                    (Prop::Tilt, tilt),
                    (Prop::Turn, turn),
                    (Prop::Rotation, roll),
                ] {
                    line(p.label(), v);
                }
            };
            if camera {
                // Where it is seen from, not the point it turns around.
                let eye = Camera::of_clip(seq, c, f).pose;
                place(eye.at(), eye.angles());
                line(Prop::ViewAngle.label(), seq.param(c, Prop::ViewAngle, f));
            } else if layer.space || light {
                let pose = seq.pose(c, f);
                place(pose.at(), pose.angles());
                line(Prop::Scale.label(), pose.scale() * 100.0);
            } else if moves {
                let p = seq.placement(c, f);
                for (name, v) in [
                    (Prop::PosX, p.x),
                    (Prop::PosY, p.y),
                    (Prop::Scale, p.scale * 100.0),
                    (Prop::Rotation, p.rotation),
                ] {
                    line(name.label(), v);
                }
            }
            for p in own.iter().filter(|p| !placed(p) && !(camera && **p == Prop::ViewAngle)) {
                line(p.label(), seq.param(c, *p, f));
            }
            for e in &c.effects {
                for p in e.params.iter().filter(|p| p.value.animated()) {
                    line(&format!("{}: {}", e.name, p.label), p.at(c.source_frame(f)));
                }
            }
            for t in &c.trackers {
                let points = seq.tracked(c, t, base, f).unwrap_or_default();
                for (i, [x, y]) in points.into_iter().enumerate() {
                    line(&format!("{} {} X", t.name, i + 1), x as f64);
                    line(&format!("{} {} Y", t.name, i + 1), y as f64);
                }
            }
        }
    }
    (out.len() > empty).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_core::{AssetId, FrameRate};
    use yarumi_project::Asset;
    use yarumi_timeline::{Clip, MotionTrack, Sample};

    #[test]
    fn a_table_holds_layers_cameras_and_tracks_as_they_are_seen() {
        let mut project = Project::new("t");
        let mut add = |source| {
            let id = AssetId::new();
            let name = "a".into();
            project.assets.push(Asset { id, name, source });
            id
        };
        let matte = add(AssetSource::ColorMatte { rgba: [255; 4] });
        let camera = add(AssetSource::Camera {});
        let mut seq = Sequence::new("s", FrameRate::fps(25), 200, 100);
        seq.tracks[0].clips.push(Clip::new(matte, "still", 0, 2, None));
        assert_eq!(motion_table(&project, &seq), None);

        let mut parent = Clip::new(matte, "say \"hi\"", 2, 2, None);
        parent.params.get_mut(Prop::PosX).expr = Some("frame * 10".into());
        parent.trackers.push(MotionTrack {
            name: "Point".into(),
            region: false,
            pattern: 5.0,
            search: 5.0,
            start: 0,
            samples: vec![
                Sample {
                    points: vec![[0.75, 0.5]],
                    score: 1.0
                };
                2
            ],
        });
        let mut child = Clip::new(matte, "child", 4, 1, None);
        child.layer.parent = Some(parent.id);
        child.params.get_mut(Prop::PosY).value = 7.0;
        // An arm whose hand reaches for something that moves.
        let bone = |name: &str, parent: Option<yarumi_core::ClipId>, x: f64| {
            let mut c = Clip::new(matte, name, 10, 3, None);
            c.layer.parent = parent;
            c.params.get_mut(Prop::PosX).value = x;
            c
        };
        let upper = bone("upper", None, 0.0);
        let lower = bone("lower", Some(upper.id), 40.0);
        let mut goal = bone("goal", None, 30.0);
        goal.params.get_mut(Prop::PosY).expr = Some("frame".into());
        let mut hand = bone("hand", Some(lower.id), 40.0);
        hand.layer.tie = Some(yarumi_timeline::Tie {
            kind: yarumi_timeline::TieKind::Reach,
            target: goal.id,
            on: false,
        });
        let mut eye = Clip::new(camera, "cam", 5, 1, None);
        eye.layer.space = true;
        seq.tracks[0].clips.extend([parent, child, eye]);
        for c in [upper, lower, goal, hand] {
            let mut t = yarumi_timeline::Track::new(TrackKind::Video, &c.name);
            t.clips.push(c);
            seq.tracks.push(t);
        }
        let table = motion_table(&project, &seq).unwrap();
        let has = |line: &str| assert!(table.lines().any(|l| l == line), "{line} is missing in\n{table}");
        assert!(!table.contains("still"));
        let x = seq.param(&seq.tracks[0].clips[1], Prop::PosX, 3);
        assert!(x != 0.0);
        has(&format!("3,0.120000,\"say \"\"hi\"\"\",\"Position X\",{x:.4}"));
        assert!(table.contains("\"upper\",\"Rotation\""));
        // A quarter of 200 pixels to the right of the layer's middle.
        has(&format!("3,0.120000,\"say \"\"hi\"\"\",\"Point 1 X\",{:.4}", x + 50.0));
        has("4,0.160000,\"child\",\"Position Y\",7.0000");
        // Far enough back that 100 pixels fill 40 degrees.
        let away = -50.0 / 20f64.to_radians().tan();
        has(&format!("5,0.200000,\"cam\",\"Position Z\",{away:.4}"));
        has("5,0.200000,\"cam\",\"View angle\",40.0000");
    }
}
