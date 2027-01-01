//! What the script of a function or a hook has beside that of an operation:
//! requests to other services, its secrets, and what signatures take.

use std::sync::Arc;

use atom_app::functions::{Request, Run};
use ring::{digest, hmac};
use rquickjs::function::{Async, Func};
use rquickjs::{Ctx, Error, IntoJs, Object, TypedArray, Value};
use serde_json::{json, Map, Value as Json};

use crate::convert::{from_js, Js};
use crate::{code, ran, Entry, FUNCTION};

type Bytes<'js> = TypedArray<'js, u8>;

/// How a call of a function went, as the prelude says it.
pub(crate) async fn outcome<'js>(
    ctx: &Ctx<'js>,
    entry: &Entry,
    run: Run,
    models: &Json,
) -> Result<Json, Error> {
    let Run {
        mut about,
        given: input,
        secrets,
        outer,
    } = run;
    about["models"] = models.clone();
    let name = about["name"].as_str().unwrap_or_default().to_string();
    let hidden = secrets.clone();
    let log = Func::from(move |error: bool, text: String| {
        let text = hide(&hidden, text);
        match error {
            true => tracing::error!(function = name, "{text}"),
            false => tracing::info!(function = name, "{text}"),
        }
    });
    let asked = outer.clone();
    let call = Func::from(Async(move |method: String, args: Value<'js>| {
        let (outer, args) = (asked.clone(), from_js(&args));
        async move {
            Js(match outer.ask(&method, args).await {
                Ok(value) => json!([value]),
                Err(e) => json!([null, code(&e), e.to_string()]),
            })
        }
    }));
    let send =
        move |ctx: Ctx<'js>, method: String, url: String, headers: Value<'js>, body: Value<'js>| {
            let outer = outer.clone();
            let headers = match from_js(&headers) {
                Json::Object(all) => all,
                _ => Map::new(),
            };
            let text = |of: Json| of.as_str().unwrap_or_default().to_string();
            let request = Request {
                method,
                url,
                headers: (headers.into_iter())
                    .map(|(name, of)| (name, text(of)))
                    .collect(),
                body: Bytes::from_value(body)
                    .ok()
                    .map(|of| bytes(&of))
                    .unwrap_or_default(),
            };
            async move {
                match outer.fetch(request).await {
                    Ok(of) => {
                        let answer = Object::new(ctx.clone())?;
                        answer.set("status", of.status)?;
                        answer.set("headers", Js(Json::Object(of.headers)))?;
                        answer.set("body", Bytes::new(ctx.clone(), of.body)?)?;
                        vec![answer].into_js(&ctx)
                    }
                    Err(e) => Js(json!([null, code(&e), e.to_string()])).into_js(&ctx),
                }
            }
        };
    let given = Object::new(ctx.clone())?;
    given.set("call", call)?;
    given.set("log", log)?;
    given.set("about", Js(about))?;
    given.set("given", Js(input))?;
    given.set("secrets", Js(Json::Object((*secrets).clone())))?;
    given.set("send", Func::from(Async(send)))?;
    given.set(
        "encode",
        Func::from(|ctx: Ctx<'js>, text: String| Bytes::new(ctx, text.into_bytes())),
    )?;
    given.set(
        "decode",
        Func::from(|of: Bytes<'js>| String::from_utf8_lossy(&bytes(&of)).into_owned()),
    )?;
    given.set(
        "sha256",
        Func::from(|ctx: Ctx<'js>, of: Bytes<'js>| {
            Bytes::new_copy(ctx, digest::digest(&digest::SHA256, &bytes(&of)))
        }),
    )?;
    given.set(
        "hmac",
        Func::from(|ctx: Ctx<'js>, key: Bytes<'js>, of: Bytes<'js>| {
            let key = hmac::Key::new(hmac::HMAC_SHA256, &bytes(&key));
            Bytes::new_copy(ctx, hmac::sign(&key, &bytes(&of)))
        }),
    )?;
    given.set(
        "same",
        Func::from(|a: Bytes<'js>, b: Bytes<'js>| same(&bytes(&a), &bytes(&b))),
    )?;
    let mut done = ran(ctx, entry, FUNCTION, given).await?;
    // What went wrong goes to the log too, or to who called.
    for part in ["broken", "message", "refused"] {
        if let Some(Json::String(text)) = done.get_mut(part) {
            *text = hide(&secrets, std::mem::take(text));
        }
    }
    Ok(done)
}

/// A copy of what `of` holds.
fn bytes(of: &Bytes<'_>) -> Vec<u8> {
    // SAFETY: the slice is gone before the script runs on.
    unsafe { of.as_bytes() }.map_or_else(Vec::new, <[u8]>::to_vec)
}

/// Whether two texts are the same. Their lengths are no secret; where they
/// differ is: each is signed with a key of this call, and that is compared.
fn same(a: &[u8], b: &[u8]) -> bool {
    let rng = ring::rand::SystemRandom::new();
    hmac::Key::generate(hmac::HMAC_SHA256, &rng)
        .is_ok_and(|key| hmac::verify(&key, a, hmac::sign(&key, b).as_ref()).is_ok())
}

/// `text` without the values of `secrets`, each of which its name stands for.
fn hide(secrets: &Arc<Map<String, Json>>, mut text: String) -> String {
    for (name, value) in secrets.iter() {
        if let Some(value) = value.as_str().filter(|value| text.contains(value)) {
            text = text.replace(value, &format!("[{name}]"));
        }
    }
    text
}
