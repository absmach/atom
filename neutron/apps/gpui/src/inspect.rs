//! Inspect: pick a caller from the test fixtures and see everything it may
//! do (every record and action, decided by the evaluator and checked
//! against Cedar), then open one decision to see why: which rules held and
//! which did not, what Cedar matched, and what each field allows.

use crate::ui;
use crate::workspace::Workspace;
use gpui_kit::component::{
    button::Button,
    select::{Select, SelectEvent, SelectState},
    theme::ActiveTheme as _,
    IndexPath, Sizable as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use neutron_core::cases::{self, Case, Suite};
use neutron_core::cedar::{CedarDecision, Engine};
use neutron_core::eval::{principal_model, Decision, Ent, Evaluator, Request, Val};
use neutron_core::policy::{Action, FieldAction, Target};
use neutron_core::schema::{PrincipalKind, Schema, Scope};

/// One record's row: its decisions per action, the evaluator's and Cedar's.
struct Row {
    id: i64,
    label: String,
    cells: Vec<(Action, bool, bool)>,
}

#[derive(Clone, PartialEq)]
struct Pick {
    model: String,
    id: i64,
    target: Target,
}

pub struct InspectView {
    workspace: Entity<Workspace>,
    callers: Vec<(String, String)>,
    tenants: Vec<(Option<i64>, String)>,
    caller: Entity<SelectState<Vec<SharedString>>>,
    tenant: Entity<SelectState<Vec<SharedString>>>,
    grid: Vec<(String, Vec<Row>)>,
    request: Option<Request>,
    pick: Option<Pick>,
    note: Option<SharedString>,
    _subs: Vec<Subscription>,
}

/// A short name for a record: its name, title or email when it has one.
fn label_of(rec: &std::collections::BTreeMap<String, Val>) -> String {
    ["name", "title", "email", "serial", "sku"]
        .iter()
        .find_map(|k| match rec.get(*k) {
            Some(Val::Str(s)) => Some(s.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

fn in_tenant(schema: &Schema, model: &str, id: i64, rec: &std::collections::BTreeMap<String, Val>, tenant: Option<i64>) -> bool {
    let Some(m) = schema.models.get(model) else { return false };
    match (&m.scope, tenant) {
        (Scope::Global, _) => true,
        (Scope::TenantRoot, Some(t)) => id == t,
        // Fixtures write references as ids or as records.
        (Scope::Tenant { field }, Some(t)) => match rec.get(field) {
            Some(Val::Ent(e)) => e.id == t,
            Some(Val::Int(i)) => *i == t,
            _ => false,
        },
        _ => false,
    }
}

impl InspectView {
    pub fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let empty = || vec![SharedString::from("")];
        let caller = cx.new(|cx| SelectState::new(empty(), Some(IndexPath::new(0)), window, cx));
        let tenant = cx.new(|cx| SelectState::new(empty(), Some(IndexPath::new(0)), window, cx));
        let subs = vec![
            cx.observe_in(&workspace, window, |this, _, window, cx| this.load(window, cx)),
            cx.subscribe(&caller, |this, _, _: &SelectEvent<Vec<SharedString>>, cx| this.compute(cx)),
            cx.subscribe(&tenant, |this, _, _: &SelectEvent<Vec<SharedString>>, cx| this.compute(cx)),
        ];
        let mut v = Self {
            workspace,
            callers: Vec::new(),
            tenants: Vec::new(),
            caller,
            tenant,
            grid: Vec::new(),
            request: None,
            pick: None,
            note: None,
            _subs: subs,
        };
        v.load(window, cx);
        v
    }

    fn data(&self, cx: &App) -> Option<(Schema, Suite)> {
        let p = self.workspace.read(cx).project.as_ref()?;
        Some((p.schema.clone()?, p.suite.clone()?))
    }

    /// The callers and tenants the fixtures hold.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((schema, suite)) = self.data(cx) else {
            self.callers.clear();
            self.grid.clear();
            cx.notify();
            return;
        };
        self.callers = PrincipalKind::ALL
            .iter()
            .flat_map(|&k| {
                let model = principal_model(&schema, k);
                let kind = format!("{k:?}").to_lowercase();
                suite.world.records.get(&model).into_iter().flatten().map(move |(id, rec)| {
                    (format!("{kind}:{id}"), format!("{kind}:{id} {}", label_of(rec)))
                })
            })
            .collect();
        self.tenants = vec![(None, "no tenant".to_string())];
        if let Some(t) = &schema.tenant {
            for (id, rec) in suite.world.records.get(t).into_iter().flatten() {
                self.tenants.insert(self.tenants.len() - 1, (Some(*id), format!("{t}#{id} {}", label_of(rec))));
            }
        }
        let labels = |v: &[(String, String)]| v.iter().map(|(_, l)| SharedString::from(l.clone())).collect::<Vec<_>>();
        let tenants: Vec<SharedString> = self.tenants.iter().map(|(_, l)| SharedString::from(l.clone())).collect();
        let (callers, keep_c, keep_t) = (labels(&self.callers), self.caller.read(cx).selected_index(cx), self.tenant.read(cx).selected_index(cx));
        self.caller.update(cx, |s, cx| {
            s.set_items(callers, window, cx);
            s.set_selected_index(keep_c.or(Some(IndexPath::new(0))), window, cx);
        });
        self.tenant.update(cx, |s, cx| {
            s.set_items(tenants, window, cx);
            s.set_selected_index(keep_t.or(Some(IndexPath::new(0))), window, cx);
        });
        self.compute(cx);
    }

    fn chosen(&self, cx: &App) -> Option<(String, Option<i64>)> {
        let c = self.caller.read(cx).selected_index(cx)?.row;
        let t = self.tenant.read(cx).selected_index(cx).map_or(0, |i| i.row);
        Some((self.callers.get(c)?.0.clone(), self.tenants.get(t).and_then(|t| t.0)))
    }

    /// Decide every record and action for the chosen caller.
    fn compute(&mut self, cx: &mut Context<Self>) {
        self.grid.clear();
        self.request = None;
        let (Some((schema, suite)), Some((caller, tenant))) = (self.data(cx), self.chosen(cx)) else {
            cx.notify();
            return;
        };
        let Some(req) = cases::request(&schema, &suite.world, &caller, tenant, suite.now) else {
            cx.notify();
            return;
        };
        let engine = Engine::new(&schema).ok();
        let ev = Evaluator::new(&schema, &suite.world, &req);
        for (model, recs) in &suite.world.records {
            let rows: Vec<Row> = recs
                .iter()
                .filter(|(id, rec)| in_tenant(&schema, model, **id, rec, tenant))
                .map(|(id, rec)| Row {
                    id: *id,
                    label: label_of(rec),
                    cells: Action::ALL
                        .iter()
                        .map(|&a| {
                            let ent = Ent { model: model.clone(), id: *id };
                            let cedar = engine.as_ref().is_some_and(|e| e.decide(&schema, &suite.world, &req, &ent, &Target::Action(a)).allowed);
                            (a, ev.decide(model, a, *id).allowed, cedar)
                        })
                        .collect(),
                })
                .collect();
            if !rows.is_empty() {
                self.grid.push((model.clone(), rows));
            }
        }
        self.request = Some(req);
        cx.notify();
    }

    /// Open a request from elsewhere (a test case).
    pub fn show(&mut self, case: &Case, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.callers.iter().position(|(c, _)| *c == case.caller) {
            self.caller.update(cx, |s, cx| s.set_selected_index(Some(IndexPath::new(i)), window, cx));
        }
        if let Some(i) = self.tenants.iter().position(|(t, _)| *t == case.tenant) {
            self.tenant.update(cx, |s, cx| s.set_selected_index(Some(IndexPath::new(i)), window, cx));
        }
        self.compute(cx);
        let target = match &case.field {
            Some(f) => Target::Field(f.clone(), if case.action == Action::Read { FieldAction::Read } else { FieldAction::Update }),
            None => Target::Action(case.action),
        };
        self.pick = Some(Pick { model: case.model.clone(), id: case.id, target });
        self.note = None;
    }

    fn decide(&self, p: &Pick, cx: &App) -> Option<(Decision, Option<CedarDecision>)> {
        let (schema, suite) = self.data(cx)?;
        let req = self.request.as_ref()?;
        let ev = Evaluator::new(&schema, &suite.world, req);
        let d = match &p.target {
            Target::Action(a) => ev.decide(&p.model, *a, p.id),
            Target::Field(f, fa) => ev.decide_field(&p.model, f, *fa, p.id),
        };
        let ent = Ent { model: p.model.clone(), id: p.id };
        let cedar = Engine::new(&schema).ok().map(|e| e.decide(&schema, &suite.world, req, &ent, &p.target));
        Some((d, cedar))
    }

    /// Append the open decision to access.tests.toml as a case.
    fn save_case(&mut self, p: &Pick, allowed: bool, cx: &mut Context<Self>) {
        let Some((caller, tenant)) = self.chosen(cx) else { return };
        let (action, field) = match &p.target {
            Target::Action(a) => (a.as_str(), None),
            Target::Field(f, fa) => (fa.as_action().as_str(), Some(f.clone())),
        };
        let mut case = format!("\n[[case]]\ncaller = \"{caller}\"\n");
        if let Some(t) = tenant {
            case += &format!("tenant = {t}\n");
        }
        case += &format!("model = \"{}\"\nid = {}\naction = \"{action}\"\n", p.model, p.id);
        if let Some(f) = field {
            case += &format!("field = \"{f}\"\n");
        }
        case += &format!("expect = {allowed}\nwhy = \"saved from Inspect\"\n");
        let ws = self.workspace.read(cx);
        let path = ws.dir.join("access.tests.toml");
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        self.note = Some(match ws.save("access.tests.toml", &format!("{}\n{}", text.trim_end(), case)) {
            Ok(()) => "saved as a test case in access.tests.toml".into(),
            Err(e) => format!("cannot save: {e}").into(),
        });
        cx.notify();
    }

    fn explain(&self, p: &Pick, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some((d, cedar)) = self.decide(p, cx) else { return div().into_any_element() };
        let what = match &p.target {
            Target::Action(a) => a.as_str().to_string(),
            Target::Field(f, fa) => format!("{} .{f}", fa.as_action().as_str()),
        };
        let caller = self.chosen(cx).map(|c| c.0).unwrap_or_default();
        let fields: Vec<(String, FieldAction)> = self
            .data(cx)
            .and_then(|(s, _)| s.models.get(&p.model).cloned())
            .map(|m| m.access.fields.iter().flat_map(|(f, rs)| rs.keys().map(move |fa| (f.clone(), *fa))).collect())
            .unwrap_or_default();
        let pick = p.clone();
        let allowed = d.allowed;
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(ui::heading("Explain"))
            .child(div().text_sm().text_color(theme.muted_foreground).child(format!("{caller} wants to {what} {}#{}", p.model, p.id)))
            .child(
                div()
                    .p_2()
                    .rounded_md()
                    .bg(if allowed { theme.success.opacity(0.15) } else { theme.danger.opacity(0.15) })
                    .text_color(if allowed { theme.success } else { theme.danger })
                    .font_weight(FontWeight::BOLD)
                    .child(if allowed { "Allowed" } else { "Denied" }),
            )
            .when_some(cedar, |el, c| {
                el.child(div().flex().gap_2().items_center().text_sm().child("Cedar").child(ui::yes_no(&theme, c.allowed))
                    .when(c.allowed != allowed, |d| d.child(div().text_color(theme.danger).child("disagrees with the evaluator: please report")))
                    .when(!c.reached_cedar, |d| d.child(div().text_xs().text_color(theme.muted_foreground).child("tenant or membership check denied first"))))
                    .when(!c.reasons.is_empty(), |d| d.child(div().text_xs().child(format!("matched {}", c.reasons.join(", ")))))
                    .children(c.errors.iter().map(|e| div().text_xs().text_color(theme.danger).child(e.clone())))
            })
            .child(ui::heading("Why"))
            .child(ui::trace(&d.trace, cx))
            .when(!fields.is_empty() && matches!(p.target, Target::Action(_)), |el| {
                el.child(ui::heading("Fields")).children(fields.into_iter().map(|(f, fa)| {
                    let sub = Pick { model: p.model.clone(), id: p.id, target: Target::Field(f.clone(), fa) };
                    let ok = self.decide(&sub, cx).is_some_and(|(d, _)| d.allowed);
                    div()
                        .id(SharedString::from(format!("f-{f}-{fa:?}")))
                        .flex()
                        .gap_2()
                        .text_sm()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pick = Some(sub.clone());
                            cx.notify();
                        }))
                        .child(div().w(px(160.)).font_family(theme.mono_font_family.clone()).child(format!("{} .{f}", fa.as_action().as_str())))
                        .child(ui::yes_no(&theme, ok))
                }))
            })
            .child(div().mt_2().flex().gap_2().items_center()
                .child(Button::new("save-case").tooltip("Append this request and its decision to access.tests.toml").small().label("Save as test case").on_click(cx.listener(move |this, _, _, cx| this.save_case(&pick, allowed, cx))))
                .when_some(self.note.clone(), |d, n| d.child(div().text_xs().text_color(theme.muted_foreground).child(n))))
            .into_any_element()
    }
}

impl Render for InspectView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();
        let bar = div()
            .flex()
            .items_center()
            .gap_2()
            .p_2()
            .border_b_1()
            .border_color(theme.border)
            .child(div().text_sm().child("Caller"))
            .child(div().w(px(240.)).child(Select::new(&self.caller).small()))
            .child(div().ml_2().text_sm().child("Tenant"))
            .child(div().w(px(220.)).child(Select::new(&self.tenant).small()))
            .when_some(self.request.as_ref(), |d, r| {
                let roles: Vec<String> = r.roles.iter().cloned().collect();
                d.child(div().ml_3().text_xs().text_color(theme.muted_foreground).child(format!(
                    "{} · roles {}",
                    if r.member { "member" } else { "not a member" },
                    if roles.is_empty() { "none".into() } else { roles.join(", ") }
                )))
            });
        let left = div().id("grid").flex_1().min_w_0().h_full().overflow_y_scroll().p_3().flex().flex_col().gap_3()
            .when(self.callers.is_empty(), |d| d.child(div().text_color(theme.muted_foreground).child("Inspect needs fixtures with callers in access.tests.toml.")))
            .children(self.grid.iter().map(|(model, rows)| {
                div()
                    .flex()
                    .flex_col()
                    .child(div().font_weight(FontWeight::BOLD).child(model.clone()))
                    .child(div().flex().text_xs().text_color(theme.muted_foreground).child(div().w(px(200.))).children(Action::ALL.map(|a| div().w(px(80.)).flex().justify_center().child(a.as_str()))))
                    .children(rows.iter().map(|r| {
                        div()
                            .flex()
                            .items_center()
                            .border_t_1()
                            .border_color(theme.border)
                            .child(div().w(px(200.)).py_1().font_family(mono.clone()).text_xs().child(format!("#{} {}", r.id, r.label)))
                            .children(r.cells.iter().map(|&(a, allowed, cedar)| {
                                let pick = Pick { model: model.clone(), id: r.id, target: Target::Action(a) };
                                let active = self.pick.as_ref() == Some(&pick);
                                div()
                                    .id(SharedString::from(format!("c-{model}-{}-{}", r.id, a.as_str())))
                                    .tooltip(crate::ui::tip("Explain this decision"))
                                    .w(px(80.))
                                    .py_1()
                                    .cursor_pointer()
                                    .rounded_sm()
                                    .when(active, |d| d.bg(theme.secondary))
                                    .hover(|s| s.bg(theme.secondary.opacity(0.6)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.pick = Some(pick.clone());
                                        this.note = None;
                                        cx.notify();
                                    }))
                                    .child(div().flex().justify_center().gap_1().child(ui::yes_no(&theme, allowed)).when(allowed != cedar, |d| d.child(div().text_color(theme.danger).child("≠"))))
                            }))
                    }))
            }));
        let right = div().id("explain").w(px(440.)).flex_shrink_0().h_full().overflow_y_scroll().p_3().border_l_1().border_color(theme.border)
            .map(|d| match self.pick.clone() {
                Some(p) => d.child(self.explain(&p, cx)),
                None => d.child(div().text_sm().text_color(theme.muted_foreground).child("Click a decision to see why.")),
            });
        div().size_full().flex().flex_col().child(bar).child(div().flex_1().min_h_0().flex().child(left).child(right))
    }
}
