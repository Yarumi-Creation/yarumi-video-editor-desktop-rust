//! Node editor of the VFX Studio. The graph belongs to the composition (`Sequence::graph`), so every change
//! is an ordinary, undoable edit and preview and export draw the same thing.

use super::App;
use super::vfx::{LABELS, layer_name, put};
use slint::{Color, ComponentHandle};
use std::rc::Rc;
use yarumi_project::AssetSource;
use yarumi_timeline::{BlendMode, EditCommand, EditError, MatteMode, Node, NodeGraph, NodeKind, Sequence};
use yarumi_ui::{MainWindow, NodeRow, NodesUi, WireRow};

/// Size of a node in the editor: width, title bar, one input row.
type Size = (f32, f32, f32);

fn height(n: &Node, (_, title, row): Size) -> f32 {
    title + n.kind.inputs().len().max(1) as f32 * row
}

/// The input a connection dropped at (x, y) goes to: the nearest one of the node there.
fn input_at(g: &NodeGraph, size: Size, x: f32, y: f32) -> Option<(u32, usize)> {
    // Input dots stick out a little on the left.
    let over = |n: &&Node| {
        (n.at[0] - 10.0..=n.at[0] + size.0).contains(&x) && (n.at[1]..=n.at[1] + height(n, size)).contains(&y)
    };
    // Later nodes are drawn on top.
    let n = g.nodes.iter().rev().find(|n| over(n) && !n.kind.inputs().is_empty())?;
    let row = ((y - n.at[1] - size.1) / size.2).max(0.0) as usize;
    Some((n.id, row.min(n.kind.inputs().len() - 1)))
}

impl App {
    /// `seq` with the viewed node connected to the output, while there is one.
    pub(super) fn viewed_sequence(&self, seq: &Sequence) -> Option<Sequence> {
        let (g, node) = (seq.graph.as_ref().filter(|g| g.on)?, self.viewed_node?);
        let (_, out) = (g.node(node)?, g.output()?.id);
        let mut s = seq.clone();
        s.graph.as_mut()?.link(Some(node), out, 0).ok()?;
        Some(s)
    }

    pub(super) fn refresh_nodes(&self, ui: &MainWindow) {
        let (g, seq) = (ui.global::<NodesUi>(), self.seq());
        let size = (g.get_node_w(), g.get_node_title(), g.get_node_row());
        let empty = NodeGraph::default();
        let graph = seq.graph.as_ref().unwrap_or(&empty);
        g.set_on(graph.on);
        let out = graph.output().map(|n| n.id);
        let used = |id| out.is_some_and(|o| graph.uses(o, id));
        let grey = Color::from_rgb_u8(0x70, 0x70, 0x80);
        let nodes = graph.nodes.iter().map(|n| {
            let (title, mode, color) = match n.kind {
                NodeKind::Output => ("Output".into(), "", grey),
                NodeKind::Background => ("Background".into(), "", grey),
                NodeKind::Merge(m) => ("Merge".into(), m.name(), grey),
                NodeKind::Matte(m) => ("Matte".into(), m.name(), grey),
                NodeKind::Layer(id) => {
                    let track = seq.tracks.iter().position(|t| t.id == id);
                    let clip = track.and_then(|t| seq.tracks[t].clips.first());
                    let (r, g, b) = LABELS[clip.map_or(0, |c| c.layer.label as usize) % LABELS.len()];
                    let name = track.map_or("", |t| {
                        clip.map_or(seq.tracks[t].name.as_str(), |_| layer_name(seq, (t, 0)))
                    });
                    let hidden = track.is_some_and(|t| seq.tracks[t].hidden);
                    let title = format!("{name}{}", if hidden { " (off)" } else { "" });
                    (title, "", Color::from_rgb_u8(r, g, b))
                }
            };
            let inputs = n.kind.inputs();
            NodeRow {
                id: n.id as i32,
                title: title.into(),
                mode: mode.into(),
                x: n.at[0],
                y: n.at[1],
                inputs: inputs.len() as i32,
                first: inputs.first().copied().unwrap_or_default().into(),
                second: inputs.get(1).copied().unwrap_or_default().into(),
                output: n.kind != NodeKind::Output,
                selected: self.node == Some(n.id),
                used: used(n.id),
                viewed: self.viewed_node == Some(n.id),
                color,
            }
        });
        put(g.get_nodes(), nodes.collect(), |m| g.set_nodes(m));
        let port = |y: f32, i: usize| y + size.1 + (i as f32 + 0.5) * size.2;
        let wires = graph.nodes.iter().flat_map(|n| {
            let from = n.inputs.iter().enumerate();
            from.filter_map(|(i, f)| {
                let f = graph.node((*f)?)?;
                Some(WireRow {
                    x1: f.at[0] + size.0,
                    y1: port(f.at[1], 0),
                    x2: n.at[0],
                    y2: port(n.at[1], i),
                    used: used(n.id),
                })
            })
        });
        put(g.get_wires(), wires.collect(), |m| g.set_wires(m));
        let fold = |f: fn(f32, f32) -> f32, of: &dyn Fn(&Node) -> f32| graph.nodes.iter().map(of).reduce(f);
        let left = fold(f32::min, &|n| n.at[0]).unwrap_or(0.0);
        let top = fold(f32::min, &|n| n.at[1]).unwrap_or(0.0);
        g.set_left(left);
        g.set_top(top);
        g.set_wide(fold(f32::max, &|n| n.at[0] + size.0).unwrap_or(1.0) - left);
        g.set_high(fold(f32::max, &|n| n.at[1] + height(n, size)).unwrap_or(1.0) - top);
    }

    /// Applies `change` to the node graph as one undo step.
    fn edit_graph(&mut self, change: impl FnOnce(&mut NodeGraph) -> Result<(), EditError>) {
        let Some(mut g) = self.seq().graph.clone() else {
            return self.status("Press \"Use nodes\" first", true);
        };
        match change(&mut g) {
            Ok(()) => {
                self.exec(EditCommand::SetGraph { graph: Some(g) });
            }
            Err(e) => self.status(e.to_string(), true),
        }
        self.refresh();
    }

    fn select_node(&mut self, id: u32) {
        self.node = Some(id);
        let track = self
            .seq()
            .graph
            .as_ref()
            .and_then(|g| g.node(id))
            .and_then(|n| match n.kind {
                NodeKind::Layer(t) => self.seq().tracks.iter().find(|o| o.id == t),
                _ => None,
            });
        // The layer's settings show in the Inspector: the clip at the playhead, or its first.
        let clip = track.and_then(|t| {
            let here = t.clips.iter().find(|c| c.contains(self.playhead));
            here.or(t.clips.first())
        });
        self.selection = clip.map(|c| c.id).into_iter().collect();
        self.refresh();
    }

    fn node_action(&mut self, what: &str) {
        if self.seq().comp.is_none() {
            return self.status("Open or create a composition first", true);
        }
        match what {
            "on" => {
                if self.seq().graph.is_some() {
                    return self.edit_graph(|g| {
                        g.on = !g.on;
                        Ok(())
                    });
                }
                // Nulls draw nothing; in the chain they would move every layer below them.
                let null = |t: &yarumi_timeline::Track| {
                    let is = |c: &yarumi_timeline::Clip| {
                        let a = self.project.asset(c.asset);
                        a.is_some_and(|a| a.source == AssetSource::Null {})
                    };
                    !t.clips.is_empty() && t.clips.iter().all(is)
                };
                let graph = Some(NodeGraph::from_layers(self.seq(), null));
                self.exec(EditCommand::SetGraph { graph });
                self.refresh();
            }
            "merge" | "matte" => {
                let kind = if what == "merge" {
                    NodeKind::Merge(BlendMode::Normal)
                } else {
                    NodeKind::Matte(MatteMode::Alpha)
                };
                let after = self.node;
                let mut id = None;
                self.edit_graph(|g| {
                    // Beside the selected node, which becomes its first input.
                    let at = after.and_then(|a| g.node(a)).filter(|n| n.kind != NodeKind::Output);
                    let (from, at) = at.map_or((None, [0.0, -90.0]), |n| {
                        (Some(n.id), [n.at[0] + 190.0, n.at[1] + 70.0])
                    });
                    let new = g.add(kind, at);
                    id = Some(new);
                    g.link(from, new, 0)
                });
                if let Some(id) = id {
                    self.select_node(id);
                }
            }
            // An adjustment layer changes what its node is given, so it is the effect node.
            // shortcut: two undo steps, the layer and its connection; one command for both if that annoys.
            "effect" => {
                if !self.seq().graph.as_ref().is_some_and(|g| g.on) {
                    return self.status("Press \"Use nodes\" first", true);
                }
                let (after, layers) = (self.node, self.seq().tracks.len());
                self.add_generated(AssetSource::Adjustment {}, "Effect", |_| {});
                let clip = self.selection.iter().next().copied();
                let track = clip.and_then(|c| self.seq().find_clip(c)).map(|(t, _)| t);
                let Some(track) = track.filter(|_| self.seq().tracks.len() > layers) else {
                    return;
                };
                let kind = NodeKind::Layer(self.seq().tracks[track].id);
                let mut id = None;
                self.edit_graph(|g| {
                    id = g.nodes.iter().find(|n| n.kind == kind).map(|n| n.id);
                    id.map_or(Ok(()), |new| g.insert(new, after))
                });
                if let Some(id) = id {
                    self.select_node(id);
                    self.status(
                        "Effect node added: give it shader effects, colour, blur or a mask like any layer",
                        false,
                    );
                }
            }
            "arrange" => self.edit_graph(|g| {
                g.arrange();
                Ok(())
            }),
            "delete" | "view" => {
                let Some(id) = self.node else {
                    return self.status("Select a node first", true);
                };
                if what == "delete" {
                    return self.edit_graph(|g| g.remove(id));
                }
                if !self.seq().graph.as_ref().is_some_and(|g| g.on) {
                    return self.status("Press \"Use nodes\" first", true);
                }
                self.viewed_node = (self.viewed_node != Some(id)).then_some(id);
                let on = self.viewed_node.is_some();
                self.refresh();
                self.status(
                    if on {
                        "The viewer shows this node's picture; press View node again to go back. Exports are not affected"
                    } else {
                        "The viewer shows the output"
                    },
                    false,
                );
            }
            _ => {}
        }
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let g = ui.global::<NodesUi>();
    let size = (g.get_node_w(), g.get_node_title(), g.get_node_row());
    let a = app.clone();
    g.on_action(move |w| a.borrow_mut().node_action(&w));
    let a = app.clone();
    g.on_select(move |id| a.borrow_mut().select_node(id as u32));
    let a = app.clone();
    g.on_move(move |id, dx, dy| {
        a.borrow_mut().edit_graph(|g| {
            if let Some(n) = g.nodes.iter_mut().find(|n| n.id == id as u32) {
                n.at = [n.at[0] + dx, n.at[1] + dy];
            }
            Ok(())
        });
    });
    let a = app.clone();
    g.on_connect(move |from, x, y| {
        a.borrow_mut().edit_graph(|g| match input_at(g, size, x, y) {
            Some((to, input)) => g.link(Some(from as u32), to, input),
            None => Err(EditError::Invalid(
                "drop the connection on the node that should take it".into(),
            )),
        });
    });
    let a = app.clone();
    g.on_disconnect(move |id, input| {
        a.borrow_mut()
            .edit_graph(|g| g.link(None, id as u32, input.max(0) as usize));
    });
    let a = app.clone();
    let names = |all: Vec<&str>| slint::ModelRc::new(slint::VecModel::from_iter(all.into_iter().map(Into::into)));
    g.set_blend_modes(names(BlendMode::ALL.map(BlendMode::name).to_vec()));
    g.set_matte_modes(names(MatteMode::ALL.map(MatteMode::name).to_vec()));
    g.on_set_mode(move |id, mode| {
        let mode = mode.max(0) as usize;
        a.borrow_mut().edit_graph(|g| {
            if let Some(n) = g.nodes.iter_mut().find(|n| n.id == id as u32) {
                n.kind = match n.kind {
                    NodeKind::Merge(m) => NodeKind::Merge(*BlendMode::ALL.get(mode).unwrap_or(&m)),
                    NodeKind::Matte(m) => NodeKind::Matte(*MatteMode::ALL.get(mode).unwrap_or(&m)),
                    k => k,
                };
            }
            Ok(())
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connections_land_on_the_nearest_input() {
        let size = (150.0, 22.0, 18.0);
        let mut g = NodeGraph::default();
        g.add(NodeKind::Background, [0.0, 0.0]);
        let m = g.add(NodeKind::Merge(BlendMode::Normal), [200.0, 0.0]);
        for (x, y, want) in [
            (195.0, 5.0, Some((m, 0))),
            (260.0, 30.0, Some((m, 0))),
            (260.0, 45.0, Some((m, 1))),
            (260.0, 58.0, Some((m, 1))),
            (260.0, 70.0, None),
            (180.0, 30.0, None),
            // The background takes nothing.
            (50.0, 30.0, None),
        ] {
            assert_eq!(input_at(&g, size, x, y), want, "{x}, {y}");
        }
    }
}
