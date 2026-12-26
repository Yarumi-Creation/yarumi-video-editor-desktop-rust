//! Node graph of a composition. Every picture layer (track) is one node that draws over its input, so
//! adjustment layers are effect nodes and nulls move what they are given; merge and matte nodes join branches.
//! The compositor turns the graph into its ordinary layer list.

use crate::edit::EditError;
use crate::layer::MatteMode;
use crate::model::{BlendMode, Sequence, TrackKind};
use serde::{Deserialize, Serialize};
use yarumi_core::TrackId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodeKind {
    /// What the composition shows. There is exactly one.
    Output,
    /// The composition's background colour.
    Background,
    /// The layer on this track.
    Layer(TrackId),
    /// The second input over the first.
    Merge(BlendMode),
    /// The first input, seen only where the second allows.
    Matte(MatteMode),
}

impl NodeKind {
    /// Names of the inputs.
    pub fn inputs(self) -> &'static [&'static str] {
        match self {
            Self::Output => &["picture"],
            Self::Background => &[],
            Self::Layer(_) => &["below"],
            Self::Merge(_) => &["below", "above"],
            Self::Matte(_) => &["picture", "matte"],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: u32,
    pub kind: NodeKind,
    /// Place in the editor.
    pub at: [f32; 2],
    /// The node each input takes its picture from.
    #[serde(default)]
    pub inputs: [Option<u32>; 2],
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NodeGraph {
    /// Off: the composition draws its layers from bottom to top and the graph is only kept.
    pub on: bool,
    pub nodes: Vec<Node>,
}

/// Most nodes visited for one picture.
const MAX_COST: usize = 512;

/// Editor distance between neighbouring nodes.
const STEP: [f32; 2] = [190.0, 90.0];

impl NodeGraph {
    /// The graph that draws `seq` the way its layer stack does: background, then each layer over the last.
    /// Tracks for which `aside` holds, and those that only cut out others, start unconnected.
    pub fn from_layers(seq: &Sequence, aside: impl Fn(&crate::Track) -> bool) -> Self {
        let mut g = Self {
            on: true,
            nodes: Vec::new(),
        };
        let mut last = g.add(NodeKind::Background, [0.0, 0.0]);
        let mut loose = 0.0;
        for t in seq.tracks.iter().filter(|t| t.kind == TrackKind::Video) {
            if seq.only_cuts(t) || aside(t) {
                loose += 1.0;
                g.add(NodeKind::Layer(t.id), [loose * STEP[0], STEP[1]]);
                continue;
            }
            let id = g.add(NodeKind::Layer(t.id), [g.nodes[last as usize].at[0] + STEP[0], 0.0]);
            g.nodes[id as usize].inputs[0] = Some(last);
            last = id;
        }
        let out = g.add(NodeKind::Output, [g.nodes[last as usize].at[0] + STEP[0], 0.0]);
        g.nodes[out as usize].inputs[0] = Some(last);
        g
    }

    pub fn node(&self, id: u32) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    fn node_mut(&mut self, id: u32) -> Result<&mut Node, EditError> {
        let n = self.nodes.iter_mut().find(|n| n.id == id);
        n.ok_or_else(|| EditError::Invalid("that node no longer exists".into()))
    }

    pub fn output(&self) -> Option<&Node> {
        self.nodes.iter().find(|n| n.kind == NodeKind::Output)
    }

    /// Adds an unconnected node and returns its id.
    pub fn add(&mut self, kind: NodeKind, at: [f32; 2]) -> u32 {
        let id = self.nodes.iter().map(|n| n.id + 1).max().unwrap_or(0);
        self.nodes.push(Node {
            id,
            kind,
            at,
            inputs: [None; 2],
        });
        id
    }

    /// Whether `node` is `other` or takes a picture from it, directly or through other nodes.
    pub fn uses(&self, node: u32, other: u32) -> bool {
        let (mut seen, mut todo) = (Vec::new(), vec![node]);
        while let Some(id) = todo.pop() {
            if id == other {
                return true;
            }
            if !seen.contains(&id) {
                seen.push(id);
                todo.extend(self.node(id).into_iter().flat_map(|n| n.inputs).flatten());
            }
        }
        false
    }

    /// Connects `from` to an input of `to` (or disconnects it with `None`), replacing what was there.
    pub fn link(&mut self, from: Option<u32>, to: u32, input: usize) -> Result<(), EditError> {
        let invalid = |m: &str| Err(EditError::Invalid(m.into()));
        if let Some(f) = from {
            match self.node(f) {
                None => return invalid("that node no longer exists"),
                Some(n) if n.kind == NodeKind::Output => return invalid("the output has no picture to pass on"),
                Some(_) if self.uses(f, to) => return invalid("that would connect the node to itself"),
                Some(_) => {}
            }
        }
        let n = self.node_mut(to)?;
        if input >= n.kind.inputs().len() {
            return invalid("that node has no such input");
        }
        n.inputs[input] = from;
        Ok(())
    }

    /// Puts `new` right after `after`, or before the output: it takes that picture, and what used it takes `new`.
    pub fn insert(&mut self, new: u32, after: Option<u32>) -> Result<(), EditError> {
        let out = self.output().map(|n| n.id);
        let after = after.filter(|a| Some(*a) != out && *a != new && self.node(*a).is_some());
        let from = after.or(self.output().and_then(|n| n.inputs[0]));
        for n in self.nodes.iter_mut().filter(|n| n.id != new) {
            // A loose end after nothing goes to the output alone.
            let takes = |i: Option<u32>| if from.is_some() { i == from } else { Some(n.id) == out };
            for i in n.inputs.iter_mut().take(n.kind.inputs().len()) {
                if takes(*i) {
                    *i = Some(new);
                }
            }
        }
        let place = from.or(out).and_then(|f| self.node(f)).map(|n| n.at);
        self.link(from, new, 0)?;
        if let Some([x, y]) = place {
            self.node_mut(new)?.at = [x + STEP[0] / 2.0, y + STEP[1]];
        }
        Ok(())
    }

    /// Removes a merge or matte node; what used it takes its first input instead. Other nodes stand for the
    /// composition itself, so they stay.
    pub fn remove(&mut self, id: u32) -> Result<(), EditError> {
        match self.node_mut(id)?.kind {
            NodeKind::Merge(_) | NodeKind::Matte(_) => self.bypass(id),
            NodeKind::Layer(_) => return Err(EditError::Invalid("delete the layer itself instead".into())),
            _ => {
                return Err(EditError::Invalid(
                    "every node graph keeps its background and output".into(),
                ));
            }
        }
        Ok(())
    }

    fn bypass(&mut self, id: u32) {
        let first = self.node(id).and_then(|n| n.inputs[0]);
        self.nodes.retain(|n| n.id != id);
        for i in self.nodes.iter_mut().flat_map(|n| &mut n.inputs) {
            if *i == Some(id) {
                *i = first;
            }
        }
    }

    /// Follows the layers of `seq`: new ones get an unconnected node, removed ones lose theirs.
    pub(crate) fn follow(&mut self, seq: &[crate::Track]) {
        let picture = |id| seq.iter().any(|t| t.id == id && t.kind == TrackKind::Video);
        let of = |n: &Node| match n.kind {
            NodeKind::Layer(t) => Some(t),
            _ => None,
        };
        while let Some(id) = self
            .nodes
            .iter()
            .find(|n| of(n).is_some_and(|t| !picture(t)))
            .map(|n| n.id)
        {
            self.bypass(id);
        }
        for t in seq.iter().filter(|t| t.kind == TrackKind::Video) {
            if !self.nodes.iter().any(|n| of(n) == Some(t.id)) {
                let low = self.nodes.iter().map(|n| n.at[1]).fold(0.0, f32::max);
                self.add(NodeKind::Layer(t.id), [0.0, low + STEP[1]]);
            }
        }
    }

    /// Places nodes in columns by how far they are from the output.
    pub fn arrange(&mut self) {
        // Longest way from each node to the output (or to a loose end).
        let mut depth: Vec<usize> = vec![0; self.nodes.len()];
        let index = |g: &Self, id: u32| g.nodes.iter().position(|n| n.id == id);
        for _ in 0..self.nodes.len() {
            for i in 0..self.nodes.len() {
                for from in self.nodes[i].inputs.into_iter().flatten() {
                    if let Some(f) = index(self, from) {
                        depth[f] = depth[f].max(depth[i] + 1).min(self.nodes.len());
                    }
                }
            }
        }
        let last = depth.iter().copied().max().unwrap_or(0);
        let mut used = vec![0.0; last + 1];
        for (n, d) in self.nodes.iter_mut().zip(depth) {
            // Loose nodes go to the first column, below what is connected.
            let column = last - d;
            n.at = [column as f32 * STEP[0], used[column] * STEP[1]];
            used[column] += 1.0;
        }
    }

    /// How many nodes are visited to draw `id`; one used twice counts twice.
    fn cost(&self, id: u32, known: &mut std::collections::HashMap<u32, usize>) -> usize {
        if let Some(c) = known.get(&id) {
            return *c;
        }
        let inputs = self.node(id).map_or([None; 2], |n| n.inputs);
        let cost = inputs
            .into_iter()
            .flatten()
            .fold(1, |sum: usize, i| sum.saturating_add(self.cost(i, known)));
        known.insert(id, cost);
        cost
    }

    /// Checks what the compositor relies on.
    pub fn check(&self) -> Result<(), String> {
        let count = |k| self.nodes.iter().filter(|n| n.kind == k).count();
        if count(NodeKind::Output) != 1 {
            return Err("a node graph needs one output".into());
        }
        for (i, n) in self.nodes.iter().enumerate() {
            if self.nodes[..i].iter().any(|o| o.id == n.id) {
                return Err(format!("two nodes share the id {}", n.id));
            }
            for from in n.inputs.into_iter().flatten() {
                if self.node(from).is_none() || self.uses(from, n.id) {
                    return Err(format!("node {} has a broken connection", n.id));
                }
            }
        }
        // Each reuse of a branch draws it again, which doubles with every merge of a node with itself.
        let mut known = std::collections::HashMap::new();
        if self.nodes.iter().any(|n| self.cost(n.id, &mut known) > MAX_COST) {
            return Err("this graph reuses its branches too often to be drawn".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EditCommand, Editor};
    use yarumi_core::FrameRate;

    fn graph(layers: usize) -> (Sequence, NodeGraph) {
        let mut s = Sequence::composition("C", FrameRate::fps(30), 64, 36, 10);
        for _ in 0..layers {
            s.push_track(TrackKind::Video);
        }
        let g = NodeGraph::from_layers(&s, |_| false);
        (s, g)
    }

    #[test]
    fn links_refuse_loops_and_wrong_ports() {
        let (_, mut g) = graph(2);
        assert_eq!(g.check(), Ok(()));
        let (back, a, b, out) = (0, 1, 2, 3);
        assert_eq!(g.output().unwrap().id, out);
        assert!(g.uses(out, back) && !g.uses(a, b));
        for (from, to, input) in [
            (Some(b), a, 0),
            (Some(a), a, 0),
            (Some(out), a, 0),
            (Some(a), b, 1),
            (None, 9, 0),
        ] {
            let before = g.clone();
            assert!(g.link(from, to, input).is_err(), "{from:?} -> {to}.{input}");
            assert_eq!(g, before);
        }
        // Rerouting b past a leaves a unused; then a can take b.
        g.link(Some(back), b, 0).unwrap();
        g.link(Some(b), a, 0).unwrap();
        g.link(None, b, 0).unwrap();
        assert_eq!(g.check(), Ok(()));
    }

    #[test]
    fn removed_nodes_pass_their_first_input_on() {
        let (_, mut g) = graph(1);
        let m = g.add(NodeKind::Merge(BlendMode::Add), [0.0; 2]);
        g.link(Some(1), m, 0).unwrap();
        g.link(Some(m), 2, 0).unwrap();
        g.remove(m).unwrap();
        assert_eq!(g.node(2).unwrap().inputs[0], Some(1));
        assert!(g.remove(0).is_err() && g.remove(1).is_err() && g.remove(2).is_err());
        assert_eq!(g.check(), Ok(()));
    }

    #[test]
    fn a_node_is_put_into_the_chain() {
        let (s, mut g) = graph(3);
        let t = |i: usize| NodeKind::Layer(s.tracks[i].id);
        // Background, three layers in a row, output.
        let (a, b, out) = (1, 2, 4);
        let new = g.add(t(0), [0.0; 2]);
        g.insert(new, Some(a)).unwrap();
        assert_eq!(g.node(new).unwrap().inputs[0], Some(a));
        assert_eq!(g.node(b).unwrap().inputs[0], Some(new));
        // After the output, or after nothing, means before the output.
        for after in [Some(out), None] {
            let last = g.output().unwrap().inputs[0];
            let new = g.add(t(0), [0.0; 2]);
            g.insert(new, after).unwrap();
            assert_eq!(g.output().unwrap().inputs[0], Some(new));
            assert_eq!(g.node(new).unwrap().inputs[0], last);
        }
        g.link(None, out, 0).unwrap();
        let new = g.add(t(0), [0.0; 2]);
        g.insert(new, None).unwrap();
        assert_eq!(g.output().unwrap().inputs[0], Some(new));
        assert_eq!(g.node(0).unwrap().inputs, [None; 2]);
        assert_eq!(g.check(), Ok(()));
    }

    #[test]
    fn runaway_reuse_is_refused() {
        let (_, mut g) = graph(0);
        let mut last = 0;
        for _ in 0..40 {
            let m = g.add(NodeKind::Merge(BlendMode::Normal), [0.0; 2]);
            g.link(Some(last), m, 0).unwrap();
            g.link(Some(last), m, 1).unwrap();
            last = m;
        }
        assert!(g.check().is_err());
    }

    #[test]
    fn the_graph_follows_the_layers() {
        let (s, g) = graph(2);
        let first = s.tracks[0].id;
        let mut ed = Editor::new(s);
        ed.execute(EditCommand::SetGraph { graph: Some(g) }).unwrap();
        ed.execute(EditCommand::RemoveTrack { track: first }).unwrap();
        ed.execute(EditCommand::AddTrack { kind: TrackKind::Video }).unwrap();
        ed.execute(EditCommand::AddTrack { kind: TrackKind::Audio }).unwrap();
        let g = ed.sequence().graph.clone().unwrap();
        let layers = g.nodes.iter().filter(|n| matches!(n.kind, NodeKind::Layer(_)));
        assert_eq!(layers.count(), 2);
        // The second layer now sits on the background.
        assert_eq!((g.nodes[1].inputs[0], g.check()), (Some(0), Ok(())));
        ed.undo();
        ed.undo();
        ed.undo();
        assert_eq!(ed.sequence().graph.as_ref().unwrap().nodes.len(), 4);
        let mut broken = g;
        broken.nodes[0].kind = NodeKind::Output;
        let cmd = EditCommand::SetGraph { graph: Some(broken) };
        assert!(matches!(ed.execute(cmd), Err(EditError::Invalid(_))));
    }

    #[test]
    fn arranging_puts_inputs_left_of_what_uses_them() {
        let (_, mut g) = graph(3);
        g.nodes.iter_mut().for_each(|n| n.at = [0.0; 2]);
        g.arrange();
        for n in &g.nodes {
            for i in n.inputs.into_iter().flatten() {
                assert!(g.node(i).unwrap().at[0] < n.at[0]);
            }
        }
    }
}
