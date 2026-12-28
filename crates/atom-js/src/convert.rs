//! Values between Atom and a script. A whole number is a `bigint` there: a
//! JavaScript number would round the large ones.

use rquickjs::{Array, BigInt, Ctx, Error, IntoJs, Object, Type, Value};
use serde_json::{Map, Number, Value as Json};

/// A JSON value on its way to a script.
pub(crate) struct Js(pub Json);

impl<'js> IntoJs<'js> for Js {
    fn into_js(self, ctx: &Ctx<'js>) -> Result<Value<'js>, Error> {
        match self.0 {
            Json::Null => Ok(Value::new_null(ctx.clone())),
            Json::Bool(b) => Ok(Value::new_bool(ctx.clone(), b)),
            Json::Number(n) => match (n.as_i64(), n.as_f64()) {
                (Some(whole), _) => BigInt::from_i64(ctx.clone(), whole)?.into_js(ctx),
                (None, Some(n)) => Ok(Value::new_float(ctx.clone(), n)),
                (None, None) => Ok(Value::new_null(ctx.clone())),
            },
            Json::String(s) => s.into_js(ctx),
            Json::Array(all) => {
                let out = Array::new(ctx.clone())?;
                for (n, of) in all.into_iter().enumerate() {
                    out.set(n, Js(of))?;
                }
                out.into_js(ctx)
            }
            Json::Object(all) => {
                let out = Object::new(ctx.clone())?;
                for (name, of) in all {
                    out.set(name, Js(of))?;
                }
                out.into_js(ctx)
            }
        }
    }
}

/// A value of a script. The prelude has made it plain: its numbers are
/// `bigint`s of 64 bits, and what is no value of a field is not there.
pub(crate) fn from_js(value: &Value<'_>) -> Json {
    match value.type_of() {
        Type::Bool => value.as_bool().into(),
        Type::Int => value.as_int().into(),
        Type::Float => {
            let number = value.as_float().and_then(Number::from_f64);
            number.map_or(Json::Null, Json::Number)
        }
        Type::BigInt => {
            let whole = value.clone().into_big_int().and_then(|n| n.to_i64().ok());
            whole.into()
        }
        Type::String => {
            let text = value.as_string().and_then(|s| s.to_string().ok());
            text.into()
        }
        Type::Array => match value.as_array() {
            Some(all) => (all.iter::<Value>().flatten())
                .map(|of| from_js(&of))
                .collect(),
            None => Json::Null,
        },
        _ => match value.as_object() {
            Some(all) => {
                let fields = all.props::<String, Value>().flatten();
                let fields: Map<String, Json> =
                    fields.map(|(name, of)| (name, from_js(&of))).collect();
                Json::Object(fields)
            }
            None => Json::Null,
        },
    }
}
