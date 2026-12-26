//! The formula of one Inspector parameter: its text, what it gives at the playhead, and the reference.

use super::App;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::rc::Rc;
use yarumi_core::ClipId;
use yarumi_timeline::expr::{FUNCTIONS, PROPS, VARIABLES, check};
use yarumi_timeline::{EditCommand, Prop};
use yarumi_ui::{MainWindow, ParamsUi};

/// Formulas to start from.
const PRESETS: [(&str, &str); 10] = [
    ("Wiggle", "wiggle(2, 40)"),
    ("Swing", "osc(0.5, 40)"),
    ("Steady change", "value + time * 90"),
    ("Loop keyframes", "loop(1)"),
    ("Back and forth", "pingpong(1)"),
    ("Spring in", "value * spring(local)"),
    ("Bounce in", "value * bounce(local)"),
    ("Smooth keyframes", "average(0.5, value)"),
    ("Follow the sound", "value * (1 + average(0.15, loudness))"),
    ("Jump on the beat", "value * (1 + 0.3 * beat)"),
];

fn help() -> Vec<String> {
    let props: Vec<_> = PROPS.iter().map(|p| p.0).collect();
    let mut out = vec![
        "Numbers, brackets, + - * / % ^ and the comparisons < <= > >= == != with && || !".to_string(),
        format!(
            "Layers: this.scale, parent.x or layer(\"Null 1\").rotation, with any of: {}",
            props.join(", ")
        ),
    ];
    out.extend(VARIABLES.iter().map(|(name, what)| format!("{name}: {what}")));
    out.extend(FUNCTIONS.iter().map(|f| f.3.to_string()));
    out
}

impl App {
    /// The clip, parameter and row whose formula is shown, while it is still in the Inspector.
    fn formula_target(&self) -> Option<(ClipId, Prop, usize)> {
        let prop = self.formula.as_ref()?.0;
        let rows = self.param_rows();
        let i = rows.iter().position(|(_, p)| *p == prop)?;
        Some((rows[i].0, prop, i))
    }

    pub(super) fn refresh_formula(&self, ui: &MainWindow) {
        let g = ui.global::<ParamsUi>();
        let target = self.formula_target();
        let Some((c, prop, row)) = target.and_then(|(id, p, i)| Some((self.clip(id)?, p, i))) else {
            g.set_formula_row(-1);
            return;
        };
        let refused = self.formula.as_ref().and_then(|f| f.1.as_ref());
        let refused = refused.filter(|(id, _)| *id == c.id).map(|(_, text)| text.as_str());
        let applied = c.params.get(prop).expr.as_deref();
        let text = refused.or(applied).unwrap_or_default();
        let (unit, _, decimals) = super::params::unit(prop);
        let result = match check(text) {
            _ if text.is_empty() => Ok("no formula".into()),
            Err(e) => Err(format!("{e} — not applied")),
            Ok(()) => self
                .seq()
                .eval_expr(c, prop, text, self.playhead)
                .map(|v| format!("= {v:.*} {unit} at the playhead", decimals.max(0) as usize))
                .map_err(|e| format!("{e} — the plain value is used")),
        };
        g.set_formula_ok(result.is_ok());
        g.set_formula_result(result.unwrap_or_else(|e| e).into());
        g.set_formula_text(text.into());
        g.set_formula_title(prop.label().into());
        g.set_formula_row(row as i32);
    }

    fn show_formula(&mut self, i: i32) {
        if let Some((_, prop)) = self.row(i) {
            let open = self.formula.as_ref().is_some_and(|f| f.0 == prop);
            self.formula = (!open).then_some((prop, None));
            self.refresh();
        }
    }

    fn set_formula(&mut self, text: &str) {
        let Some((clip, prop, _)) = self.formula_target() else {
            return;
        };
        let expr = Some(text.trim().to_string()).filter(|t| !t.is_empty());
        // A text with a mistake stays in the field to be corrected.
        let refused = expr.clone().filter(|t| check(t).is_err());
        let same = self.clip(clip).is_some_and(|c| c.params.get(prop).expr == expr);
        if refused.is_none() && !same {
            self.exec(EditCommand::SetExpr { clip, prop, expr });
        }
        self.formula = Some((prop, refused.map(|text| (clip, text))));
        self.refresh();
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let g = ui.global::<ParamsUi>();
    let list = |v: Vec<SharedString>| ModelRc::from(Rc::new(VecModel::from(v)));
    g.set_formula_presets(list(PRESETS.iter().map(|p| p.0.into()).collect()));
    g.set_formula_help(list(help().into_iter().map(Into::into).collect()));
    let a = app.clone();
    g.on_show_formula(move |i| a.borrow_mut().show_formula(i));
    let a = app.clone();
    g.on_set_formula(move |t| a.borrow_mut().set_formula(&t));
    let a = app.clone();
    g.on_formula_preset(move |i| {
        if let Some((_, text)) = PRESETS.get(i.max(0) as usize) {
            a.borrow_mut().set_formula(text);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offered_formulas_are_valid() {
        for (name, text) in PRESETS {
            assert_eq!(check(text), Ok(()), "{name}");
        }
        for (name, _) in VARIABLES {
            assert_eq!(check(name), Ok(()));
        }
        for (name, least, _, usage) in FUNCTIONS {
            let args = vec!["1"; least].join(",");
            assert_eq!(check(&format!("{name}({args})")), Ok(()));
            assert!(usage.starts_with(name));
        }
    }
}
