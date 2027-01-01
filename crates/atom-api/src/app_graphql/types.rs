//! The types and fields of an app's GraphQL, from the one description of its
//! models that its clients in every language come from.

use async_graphql::dynamic::{
    Enum, EnumItem, Field, FieldFuture, InputObject, InputValue, Object, Scalar, Schema,
    SchemaBuilder, SchemaError, TypeRef,
};
use async_graphql::Value;
use proton_core::api::{Kind, Value as Described};
use proton_core::operations::{Answer, InputType};

use super::names::{upper, By, Called, Catalog, Names, Of, Out};
use super::read::{self, Args, Node, Page};
use super::write::{self, Do, Results, Written};

/// The schema of the app in `catalog`, before limits are set.
pub fn build(catalog: &'static Catalog<'static>) -> Result<SchemaBuilder, SchemaError> {
    let mut query = Object::new("Query");
    let mut mutation = Object::new("Mutation");
    let mut types = Types {
        catalog,
        writes: Names::default(),
        all: Vec::new(),
    };
    for of in catalog.models.values() {
        query = types.reads(query, of);
        types.record(of);
        mutation = types.writes(mutation, of);
    }
    for called in &catalog.operations {
        mutation = types.operation(mutation, called);
    }
    if catalog.models.is_empty() {
        let none = Field::new("app", TypeRef::named("String"), |_| {
            FieldFuture::from_value(None)
        });
        query = query.field(none.description("This Atom has no app yet"));
    }
    let writes = (!types.writes.is_empty()).then_some("Mutation");
    let mut schema = Schema::build("Query", writes, None).register(query);
    if writes.is_some() {
        schema = schema.register(mutation);
    }
    for (name, says) in [
        ("Long", "A whole number of up to 64 bits"),
        ("Timestamp", "Seconds since 1970"),
    ] {
        let whole = |v: &Value| matches!(v, Value::Number(n) if n.is_i64());
        schema = schema.register(Scalar::new(name).description(says).validator(whole));
    }
    schema = schema.register(Scalar::new("JSON").description("Any JSON"));
    let written = Object::new("Written").field(written_id());
    schema = schema.register(written.description("The record that was written"));
    for of in catalog.enums.values() {
        schema = schema.register(Enum::new(&of.ty).items(of.values.iter().map(EnumItem::new)));
        schema = schema.register(tests(InputObject::new(&of.filter), &of.ty, false));
    }
    for (ty, ranks) in [
        ("String", true),
        ("Long", true),
        ("Timestamp", true),
        ("ID", false),
        ("Boolean", false),
    ] {
        let name = format!("{}Filter", if ty == "ID" { "Id" } else { ty });
        schema = schema.register(tests(InputObject::new(name), ty, ranks));
    }
    let there = InputValue::new("isNull", TypeRef::named(TypeRef::BOOLEAN));
    schema = schema.register(InputObject::new("JSONFilter").field(there));
    for ty in types.all {
        schema = match ty {
            Made::Object(o) => schema.register(o),
            Made::Input(i) => schema.register(i),
            Made::Enum(e) => schema.register(e),
        };
    }
    Ok(schema)
}

/// What may be asked of a value of `ty`.
fn tests(mut of: InputObject, ty: &str, ranks: bool) -> InputObject {
    let ops: &[&str] = match ranks {
        true => &["eq", "ne", "lt", "le", "gt", "ge"],
        false => &["eq", "ne"],
    };
    for op in ops {
        of = of.field(InputValue::new(*op, TypeRef::named(ty)));
    }
    of.field(InputValue::new("in", TypeRef::named_nn_list(ty)))
        .field(InputValue::new("isNull", TypeRef::named(TypeRef::BOOLEAN)))
}

fn written_id() -> Field {
    Field::new("id", TypeRef::named_nn(TypeRef::ID), |ctx| {
        FieldFuture::new(async move {
            let of = ctx.parent_value.try_downcast_ref::<Written>()?;
            Ok(Some(Value::from(of.id.clone())))
        })
    })
}

fn arg(name: &str, ty: TypeRef, says: &str) -> InputValue {
    let of = InputValue::new(name, ty);
    match says {
        "" => of,
        says => of.description(says),
    }
}

fn may(ty: &str) -> TypeRef {
    TypeRef::named(ty)
}

fn must(ty: &str) -> TypeRef {
    TypeRef::named_nn(ty)
}

const RETRY: &str =
    "A name of your own for this write: sent again under it, for a day, it is made once";
const REVISION: &str =
    "The revision that you read: when someone else wrote the record since, nothing is written";
const TENANT: &str = "The tenant to work in, when the token does not say";

/// `field` with the arguments that every write of a record of `of` takes.
fn ended(of: &Of, field: Field) -> Field {
    let field = field.argument(arg("retryKey", may(TypeRef::STRING), RETRY));
    match of.tenant {
        true => field.argument(arg("tenantId", may(TypeRef::ID), TENANT)),
        false => field,
    }
}

enum Made {
    Object(Object),
    Input(InputObject),
    Enum(Enum),
}

struct Types {
    catalog: &'static Catalog<'static>,
    /// What the mutations are called: a write of a model and an operation, or
    /// the operations `Item.reserve` and `Item.Reserve`, may want one name.
    writes: Names,
    all: Vec<Made>,
}

impl Types {
    /// The type of `v`, a value of `model`.
    fn of(&self, model: &str, v: &Described) -> &'static str {
        match v.kind {
            Kind::Text | Kind::Caller => TypeRef::STRING,
            Kind::Number { .. } => "Long",
            Kind::Time => "Timestamp",
            Kind::Bool => TypeRef::BOOLEAN,
            Kind::Id(_) => TypeRef::ID,
            Kind::Json => "JSON",
            Kind::Roles => TypeRef::STRING,
            Kind::OneOf(name, _) => {
                (self.catalog.enum_of(name, model, &v.name)).map_or(TypeRef::STRING, |e| &e.ty)
            }
        }
    }

    /// What a filter asks of `v`, a value of `model`, with.
    fn filter(&self, model: &str, v: &Described) -> String {
        if let Kind::OneOf(name, _) = v.kind {
            if let Some(of) = self.catalog.enum_of(name, model, &v.name) {
                return of.filter.clone();
            }
        }
        match (&v.kind, self.of(model, v)) {
            (Kind::Roles, _) => "JSONFilter".into(),
            (_, TypeRef::ID) => "IdFilter".into(),
            (_, ty) => format!("{ty}Filter"),
        }
    }

    /// The arguments of a list of `of`, at any level.
    fn listed(&self, field: Field, of: &Of) -> Field {
        let mut field = field.argument(arg("filter", may(&of.filter), ""));
        if of.searched() {
            let says = "Words to find, each in some text of the record that you may read";
            field = field.argument(arg("search", may(TypeRef::STRING), says));
        }
        field.argument(arg("sort", may(&of.sort), ""))
    }

    /// `items(…)` and `item(id)`.
    fn reads(&mut self, query: Object, of: &'static Of<'static>) -> Object {
        let catalog = self.catalog;
        let many = Field::new(&of.many, must(&of.page), move |ctx| {
            FieldFuture::new(async move { read::many(catalog, of, ctx).await })
        });
        let says = "How many: 50 without it, 1000 at most";
        let mut many = self
            .listed(many, of)
            .argument(arg("first", may(TypeRef::INT), says))
            .argument(arg(
                "after",
                may(TypeRef::STRING),
                "The `next` of the page before",
            ));
        let one = Field::new(&of.one, may(&of.ty), move |ctx| {
            FieldFuture::new(async move { read::one(catalog, of, ctx).await })
        });
        let mut one = one.argument(arg("id", must(TypeRef::ID), ""));
        if of.tenant {
            many = many.argument(arg("tenantId", may(TypeRef::ID), TENANT));
            one = one.argument(arg("tenantId", may(TypeRef::ID), TENANT));
        }

        let nodes = Field::new("nodes", TypeRef::named_nn_list_nn(&of.ty), |ctx| {
            FieldFuture::new(async move {
                let key = ctx.field();
                let page = ctx.parent_value.try_downcast_ref::<Page>()?;
                Ok(Some(page.nodes(read::key(&key))))
            })
        });
        let next = Field::new("next", may(TypeRef::STRING), |ctx| {
            FieldFuture::new(async move {
                let page = ctx.parent_value.try_downcast_ref::<Page>()?;
                Ok(page.next.clone().map(Value::from))
            })
        });
        let total = Field::new("total", must("Long"), |ctx| {
            FieldFuture::new(async move {
                let page = ctx.parent_value.try_downcast_ref::<Page>()?;
                Ok(Some(Value::from(page.total.unwrap_or_default())))
            })
        });
        self.all.push(Made::Object(
            Object::new(&of.page)
                .field(nodes)
                .field(next.description(
                    "Send it as `after` for the page that follows; null on the last page",
                ))
                .field(total.description("How many there are in all: counted when asked for")),
        ));
        query.field(many).field(one)
    }

    /// The type of a record, and what a list of them is asked with.
    fn record(&mut self, of: &'static Of<'static>) {
        let described = |field: &str| of.shape.record.iter().find(|v| v.name == field);
        let mut record = Object::new(&of.ty);
        for (name, out) in &of.out {
            record = record.field(match out {
                Out::Value(field) => {
                    let ty = match described(field) {
                        None => must(TypeRef::ID),
                        Some(v) => {
                            let (ty, roles) = (self.of(of.model(), v), v.kind == Kind::Roles);
                            match (roles, v.null) {
                                (true, true) => TypeRef::named_nn_list(ty),
                                (true, false) => TypeRef::named_nn_list_nn(ty),
                                (_, true) => may(ty),
                                (_, false) => must(ty),
                            }
                        }
                    };
                    Field::new(name, ty, move |ctx| {
                        FieldFuture::new(async move {
                            Ok(ctx.parent_value.try_downcast_ref::<Node>()?.value(field))
                        })
                    })
                }
                Out::One { field, target } => {
                    let ty = may(&self.catalog.models[target].ty);
                    Field::new(name, ty, move |ctx| {
                        FieldFuture::new(async move {
                            let key = ctx.field();
                            let node = ctx.parent_value.try_downcast_ref::<Node>()?;
                            Ok(node.one(field, read::key(&key)))
                        })
                    })
                }
                Out::Many { target, .. } => {
                    let target = &self.catalog.models[target];
                    let its = Field::new(name, TypeRef::named_nn_list_nn(&target.ty), |ctx| {
                        FieldFuture::new(async move {
                            let key = ctx.field();
                            let node = ctx.parent_value.try_downcast_ref::<Node>()?;
                            Ok(Some(node.many(read::key(&key))))
                        })
                    });
                    let says = "How many: 10 without it";
                    self.listed(its, target)
                        .argument(arg("first", may(TypeRef::INT), says))
                }
                Out::Allowed => {
                    let ty = || TypeRef::named_nn_list_nn(&of.action);
                    let its = Field::new(name, ty(), move |ctx| {
                        FieldFuture::new(async move {
                            let args = Args::of(&ctx.field())?;
                            let node = ctx.parent_value.try_downcast_ref::<Node>()?;
                            Ok(Some(node.allowed(of, &args)?))
                        })
                    });
                    its.argument(arg("actions", ty(), ""))
                        .description("Those of `actions` that you may do with the record now")
                }
            });
        }
        self.all.push(Made::Object(record));
        if !of.actions.is_empty() {
            let named = |(name, action): (&String, &String)| {
                EnumItem::new(name).description(format!("`{action}`"))
            };
            let actions = Enum::new(&of.action).items(of.actions.iter().map(named));
            self.all.push(Made::Enum(actions));
        }

        let mut filter = InputObject::new(&of.filter);
        for (name, by) in &of.filters {
            filter = filter.field(match by {
                By::Value(field) => {
                    let v = described(field).map(|v| self.filter(of.model(), v));
                    InputValue::new(name, may(v.as_deref().unwrap_or("IdFilter")))
                }
                By::Has { field, target } => {
                    let says = match of.out.get(name) {
                        Some(Out::Many { .. }) => {
                            format!("There is one in `{field}` that all of this holds for")
                        }
                        _ => String::new(),
                    };
                    arg(name, may(&self.catalog.models[target].filter), &says)
                }
            });
        }
        self.all.push(Made::Input(filter));
        let sort = InputObject::new(&of.sort)
            .field(InputValue::new("field", must(&of.sort_field)))
            .field(InputValue::new("desc", may(TypeRef::BOOLEAN)));
        self.all.push(Made::Input(sort));
        let by = Enum::new(&of.sort_field).items(of.sorts.keys().map(EnumItem::new));
        self.all.push(Made::Enum(by));
    }

    /// What a write of a record of `of` answers.
    fn answers(&mut self, of: &'static Of<'static>) {
        let catalog = self.catalog;
        let revision = Field::new("revision", may("Long"), |ctx| {
            FieldFuture::new(async move {
                let of = ctx.parent_value.try_downcast_ref::<Written>()?;
                Ok(of.revision.map(Value::from))
            })
        });
        let record = Field::new("record", may(&of.ty), move |ctx| {
            FieldFuture::new(async move { write::record(catalog, of, ctx).await })
        });
        let written = Object::new(&of.written)
            .field(written_id())
            .field(record.description("The record as you may read it now; null when you may not"));
        self.all.push(Made::Object(match of.shape.model.revision() {
            Some(_) => {
                written.field(revision.description("What the record is at now, when it counts"))
            }
            None => written,
        }));
    }

    /// A mutation of a record of `of` that is there.
    fn change(
        &mut self,
        of: &'static Of<'static>,
        name: &str,
        ty: &str,
        what: Do<'static>,
    ) -> Field {
        let mut field =
            self.mutation(of, name, ty, what)
                .argument(arg("id", must(TypeRef::ID), ""));
        if of.shape.model.revision().is_some() {
            field = field.argument(arg("revision", must("Long"), REVISION));
        }
        field
    }

    fn mutation(
        &mut self,
        of: &'static Of<'static>,
        name: &str,
        ty: &str,
        what: Do<'static>,
    ) -> Field {
        Field::new(self.writes.take(name), must(ty), move |ctx| {
            FieldFuture::new(async move { write::write(of, what, ctx).await })
        })
    }

    /// An input of `values`, each needed unless it may be left out.
    fn input(&mut self, of: &Of, name: &str, values: &[&Described]) {
        let mut input = InputObject::new(name);
        for v in values {
            let ty = self.of(of.model(), v);
            let ty = match (v.kind == Kind::Roles, v.optional || v.null) {
                (true, true) => TypeRef::named_nn_list(ty),
                (true, false) => TypeRef::named_nn_list_nn(ty),
                (_, true) => may(ty),
                (_, false) => must(ty),
            };
            let says = match v.kind {
                Kind::Caller => "`kind:id`, such as `human:…`",
                _ => "",
            };
            input = input.field(arg(&v.name, ty, says));
        }
        self.all.push(Made::Input(input));
    }

    /// Create, update, delete and changes to sets, as the rules let someone.
    fn writes(&mut self, mut to: Object, of: &'static Of<'static>) -> Object {
        self.answers(of);
        let name = upper(&of.one);
        if of.creates() {
            let mut field = self.mutation(of, &format!("create{name}"), &of.written, Do::Create);
            let values: Vec<&Described> = of.shape.create.iter().flatten().collect();
            if !values.is_empty() {
                let ty = match values.iter().all(|v| v.optional) {
                    true => may(&of.input),
                    false => must(&of.input),
                };
                field = field.argument(arg("input", ty, ""));
                self.input(of, &of.input, &values);
            }
            to = to.field(ended(of, field));
        }
        let changes = |v: &&Described| of.shape.changes(&v.name);
        let values: Vec<&Described> = of.shape.update.iter().filter(changes).collect();
        if !values.is_empty() {
            let mut field = self.change(of, &format!("update{name}"), &of.written, Do::Update);
            field = field.argument(arg("set", may(&of.set), "The new values"));
            self.input(of, &of.set, &values);
            let adds: Vec<&Described> = values.iter().filter(|v| v.adds).copied().collect();
            if !adds.is_empty() {
                let says = "Amounts to add to what the record holds, whoever else changes it";
                field = field.argument(arg("add", may(&of.add), says));
                self.input(of, &of.add, &adds);
            }
            to = to.field(ended(of, field));
        }
        if of.deletes() {
            let field = self.change(of, &format!("delete{name}"), "Written", Do::Delete);
            to = to.field(ended(of, field));
        }
        if of.shape.create.is_some() {
            for (field, target) in of.shape.sets.iter().filter(|(f, _)| of.shape.changes(f)) {
                let set = upper(field);
                for (name, remove) in [
                    (format!("addTo{name}{set}"), false),
                    (format!("removeFrom{name}{set}"), true),
                ] {
                    let what = Do::Member { field, remove };
                    let says = format!("The {target}");
                    let change = self.change(of, &name, &of.written, what);
                    let change = change.argument(arg("member", must(TypeRef::ID), &says));
                    to = to.field(ended(of, change));
                }
            }
        }
        to
    }

    /// The type of a value that an operation takes.
    fn taken(&self, ty: &InputType) -> &'static str {
        match ty {
            InputType::Long => "Long",
            InputType::String => TypeRef::STRING,
            InputType::Bool => TypeRef::BOOLEAN,
            InputType::Record { .. } => TypeRef::ID,
            InputType::Enum { name, .. } => {
                (self.catalog.enum_of(Some(name), "", "")).map_or(TypeRef::STRING, |e| &e.ty)
            }
        }
    }

    /// The type of a value that an operation answers with. A record can be
    /// read from it, as one that was written.
    fn answered(&self, ty: &InputType) -> &'static str {
        match ty {
            InputType::Record { model } => {
                (self.catalog.models.get(model)).map_or("Written", |of| &of.written)
            }
            _ => self.taken(ty),
        }
    }

    /// `itemReserve(id, quantity)`.
    fn operation(&mut self, to: Object, called: &'static Called<'static>) -> Object {
        let operation = called.of;
        let of = &self.catalog.models[&operation.model];
        let mut names = Names::default();
        for own in ["id", "retryKey", "tenantId"] {
            names.take(own);
        }
        let args: Vec<(String, String)> = (operation.input.keys())
            .map(|input| (names.take(input), input.clone()))
            .collect();
        // For as long as the schema, which is as long as the process.
        let args: &'static [(String, String)] = Vec::leak(args);
        let ty = match &operation.result {
            Answer::One(ty) => self.answered(ty),
            Answer::Fields(fields) => {
                let mut result = Object::new(&called.result);
                for (name, field) in fields {
                    let (ty, of) = (self.answered(&field.ty), &field.ty);
                    let ty = match field.optional {
                        true => may(ty),
                        false => must(ty),
                    };
                    result = result.field(Field::new(name, ty, move |ctx| {
                        FieldFuture::new(async move {
                            let all = ctx.parent_value.try_downcast_ref::<Results>()?;
                            Ok(all.field(name, of))
                        })
                    }));
                }
                let says = format!("What `{}` answers with", operation.name);
                self.all.push(Made::Object(result.description(says)));
                &called.result
            }
        };
        let mut field = self
            .mutation(of, &called.name, ty, Do::Execute(operation, args))
            .argument(arg(
                "id",
                must(TypeRef::ID),
                &format!("The {}", operation.model),
            ));
        for ((arg, _), input) in args.iter().zip(operation.input.values()) {
            let ty = self.taken(&input.ty);
            field = field.argument(InputValue::new(
                arg,
                match input.optional {
                    true => may(ty),
                    false => must(ty),
                },
            ));
        }
        to.field(ended(of, field).description(format!("Runs the operation `{}`", operation.name)))
    }
}
