//! A layered layout of the model graph, left to right: a model sits left of
//! the models it references. Ranks come from the longest path (cycles broken
//! where a depth-first walk finds them), order within a rank from a few
//! barycenter sweeps, which keeps most edges from crossing.

use proton_core::schema::{FieldType, Model, Origin, Schema, Scope};

pub const WIDTH: f32 = 250.;
pub const HEADER: f32 = 30.;
pub const ROW: f32 = 21.;
const PAD: f32 = 6.;
const GAP_X: f32 = 110.;
const GAP_Y: f32 = 40.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    /// The tenant model.
    Root,
    /// Lives inside the tenant.
    Scoped,
    Global,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct FieldRow {
    pub name: String,
    pub ty: String,
    pub implicit: bool,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct NodeBox {
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub h: f32,
    pub tone: Tone,
    /// All but the project's own are drawn dimmer.
    pub made: Made,
    pub principal: bool,
    pub rules: usize,
    pub origin: &'static str,
    pub fields: Vec<FieldRow>,
}

impl NodeBox {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.x + WIDTH && y >= self.y && y <= self.y + self.h
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    /// The row of the referencing field in `from`.
    pub row: usize,
    pub label: String,
    /// A tenant column the compiler added.
    pub implicit: bool,
}

/// Where a model comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Made {
    /// The project declares it, or adds to a built-in one.
    Project,
    /// It ships with Proton.
    BuiltIn,
    /// Proton derives it from the project: join tables, grants.
    Generated,
}

/// Which models to show beside the project's own.
#[derive(Clone, Copy, Debug)]
pub struct Show {
    pub built_in: bool,
    pub generated: bool,
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Layout {
    pub nodes: Vec<NodeBox>,
    pub edges: Vec<Edge>,
}

pub fn type_text(ty: &FieldType, optional: bool) -> String {
    let s = match ty {
        FieldType::Scalar { scalar } => format!("{scalar:?}").to_lowercase(),
        FieldType::Enum { values, .. } => values.join(" | "),
        FieldType::Ref { target } => target.clone(),
        FieldType::PrincipalRef => "principal".into(),
        FieldType::Many { target, .. } => format!("{target}[]"),
        FieldType::Roles => "roles".into(),
    };
    if optional {
        s + "?"
    } else {
        s
    }
}

fn target(ty: &FieldType) -> Option<&str> {
    match ty {
        FieldType::Ref { target } | FieldType::Many { target, .. } => Some(target),
        _ => None,
    }
}

fn made(m: &Model) -> Made {
    match m.origin {
        Origin::Project | Origin::Extended => Made::Project,
        Origin::Prelude => Made::BuiltIn,
        Origin::Generated => Made::Generated,
    }
}

pub fn shown(m: &Model, show: Show) -> bool {
    match made(m) {
        Made::Project => true,
        Made::BuiltIn => show.built_in,
        Made::Generated => show.generated,
    }
}

pub fn layout(schema: &Schema, show: Show) -> Layout {
    let models: Vec<&Model> = schema.models.values().filter(|m| shown(m, show)).collect();
    let index = |name: &str| models.iter().position(|m| m.name == name);
    let n = models.len();

    let mut edges = Vec::new();
    for (i, m) in models.iter().enumerate() {
        for (row, f) in m.fields.values().enumerate() {
            let Some(t) = target(&f.ty) else { continue };
            let Some(j) = index(t) else { continue };
            if i == j {
                continue;
            }
            let label = match f.ty {
                FieldType::Many { .. } => format!("{}[]", f.name),
                _ => f.name.clone(),
            };
            edges.push(Edge {
                from: i,
                to: j,
                row,
                label,
                implicit: f.implicit,
            });
        }
    }

    let rank = ranks(n, &edges);
    let layers = order(n, &edges, &rank);

    let height = |m: &Model| HEADER + m.fields.len() as f32 * ROW + PAD;
    let mut nodes: Vec<Option<NodeBox>> = vec![None; n];
    let heights: Vec<f32> = layers
        .iter()
        .map(|l| l.iter().map(|&i| height(models[i]) + GAP_Y).sum::<f32>() - GAP_Y)
        .collect();
    let tallest = heights.iter().cloned().fold(0., f32::max);
    for (r, layer) in layers.iter().enumerate() {
        let mut y = (tallest - heights[r]) / 2.;
        for &i in layer {
            let m = models[i];
            let h = height(m);
            nodes[i] = Some(node(m, r as f32 * (WIDTH + GAP_X), y, h));
            y += h + GAP_Y;
        }
    }
    Layout {
        nodes: nodes
            .into_iter()
            .map(|n| n.expect("every model is placed"))
            .collect(),
        edges,
    }
}

fn node(m: &Model, x: f32, y: f32, h: f32) -> NodeBox {
    NodeBox {
        name: m.name.clone(),
        x,
        y,
        h,
        tone: match m.scope {
            Scope::TenantRoot => Tone::Root,
            Scope::Tenant { .. } => Tone::Scoped,
            Scope::Global => Tone::Global,
        },
        made: made(m),
        principal: m.principal.is_some(),
        rules: m.access.actions.len() + m.access.fields.values().map(|f| f.len()).sum::<usize>(),
        origin: match m.origin {
            Origin::Prelude => "built-in",
            Origin::Project => "project",
            Origin::Extended => "extended",
            Origin::Generated => "generated",
        },
        fields: m
            .fields
            .values()
            .map(|f| FieldRow {
                name: f.name.clone(),
                ty: type_text(&f.ty, f.optional),
                implicit: f.implicit,
            })
            .collect(),
    }
}

/// Longest path from the sources; edges that close a cycle are ignored.
fn ranks(n: usize, edges: &[Edge]) -> Vec<usize> {
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); n];
    for e in edges {
        out[e.from].push(e.to);
    }
    // Depth-first: keep only edges that do not point back into the stack.
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        New,
        Open,
        Done,
    }
    let mut mark = vec![Mark::New; n];
    let mut forward: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut post = Vec::with_capacity(n);
    fn visit(
        v: usize,
        out: &[Vec<usize>],
        mark: &mut [Mark],
        forward: &mut [Vec<usize>],
        post: &mut Vec<usize>,
    ) {
        mark[v] = Mark::Open;
        for &w in &out[v] {
            match mark[w] {
                Mark::Open => {}
                Mark::New => {
                    forward[v].push(w);
                    visit(w, out, mark, forward, post);
                }
                Mark::Done => forward[v].push(w),
            }
        }
        mark[v] = Mark::Done;
        post.push(v);
    }
    for v in 0..n {
        if mark[v] == Mark::New {
            visit(v, &out, &mut mark, &mut forward, &mut post);
        }
    }
    // Reverse post-order is a topological order of the forward edges.
    let mut rank = vec![0; n];
    for &v in post.iter().rev() {
        for &w in &forward[v] {
            rank[w] = rank[w].max(rank[v] + 1);
        }
    }
    rank
}

/// The layers, each ordered to reduce crossings.
fn order(n: usize, edges: &[Edge], rank: &[usize]) -> Vec<Vec<usize>> {
    let layers_n = rank.iter().max().map_or(0, |r| r + 1);
    let mut layers: Vec<Vec<usize>> = vec![Vec::new(); layers_n];
    for v in 0..n {
        layers[rank[v]].push(v);
    }
    let mut neighbours: Vec<Vec<usize>> = vec![Vec::new(); n];
    for e in edges {
        neighbours[e.from].push(e.to);
        neighbours[e.to].push(e.from);
    }
    let mut pos = vec![0f32; n];
    let place = |layers: &[Vec<usize>], pos: &mut [f32]| {
        for l in layers {
            for (i, &v) in l.iter().enumerate() {
                pos[v] = (i as f32 + 0.5) / l.len() as f32;
            }
        }
    };
    place(&layers, &mut pos);
    for sweep in 0..8 {
        let ids: Vec<usize> = if sweep % 2 == 0 {
            (0..layers_n).collect()
        } else {
            (0..layers_n).rev().collect()
        };
        for r in ids {
            let mut keyed: Vec<(f32, usize)> = layers[r]
                .iter()
                .map(|&v| {
                    let ns: Vec<f32> = neighbours[v]
                        .iter()
                        .filter(|&&w| rank[w] != r)
                        .map(|&w| pos[w])
                        .collect();
                    let key = if ns.is_empty() {
                        pos[v]
                    } else {
                        ns.iter().sum::<f32>() / ns.len() as f32
                    };
                    (key, v)
                })
                .collect();
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
            layers[r] = keyed.into_iter().map(|(_, v)| v).collect();
            place(&layers, &mut pos);
        }
    }
    layers
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(from: usize, to: usize) -> Edge {
        Edge {
            from,
            to,
            row: 0,
            label: String::new(),
            implicit: false,
        }
    }

    #[test]
    fn referencing_models_sit_left_of_their_targets() {
        // 0 -> 1 -> 2, 0 -> 2
        let r = ranks(3, &[edge(0, 1), edge(1, 2), edge(0, 2)]);
        assert_eq!(r, vec![0, 1, 2]);
    }

    #[test]
    fn cycles_still_get_ranks() {
        let r = ranks(2, &[edge(0, 1), edge(1, 0)]);
        assert_ne!(r[0], r[1]);
    }

    const ALL: Show = Show {
        built_in: true,
        generated: true,
    };

    #[test]
    fn built_in_and_generated_models_hide_apart() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/grants");
        let p = proton_core::project::load(&dir).unwrap();
        let s = p.schema.expect("example compiles");
        let has = |show: Show, made: Made| layout(&s, show).nodes.iter().any(|n| n.made == made);
        for made in [Made::Project, Made::BuiltIn, Made::Generated] {
            assert!(has(ALL, made), "{made:?}");
        }
        let no_generated = Show {
            generated: false,
            ..ALL
        };
        assert!(has(no_generated, Made::BuiltIn) && !has(no_generated, Made::Generated));
        let no_built_in = Show {
            built_in: false,
            ..ALL
        };
        assert!(has(no_built_in, Made::Generated) && !has(no_built_in, Made::BuiltIn));
    }

    #[test]
    fn every_model_is_placed_without_overlap() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects");
        let p = proton_core::project::load(&dir).unwrap();
        let s = p.schema.expect("example compiles");
        let l = layout(&s, ALL);
        assert_eq!(l.nodes.len(), s.models.len());
        for (i, a) in l.nodes.iter().enumerate() {
            for b in &l.nodes[i + 1..] {
                let apart = a.x + WIDTH <= b.x
                    || b.x + WIDTH <= a.x
                    || a.y + a.h <= b.y
                    || b.y + b.h <= a.y;
                assert!(apart, "{} overlaps {}", a.name, b.name);
            }
        }
    }
}
