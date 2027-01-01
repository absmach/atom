//! MCP (Model Context Protocol) server over Streamable HTTP at `POST /mcp`.
//!
//! Stateless: each request carries one JSON-RPC message and gets a plain
//! `application/json` reply — no sessions and no SSE stream (`GET` answers 405,
//! which the spec permits). Bearer-only: cookie auth is ambient, so it is
//! refused here rather than letting a browser drive tool calls.
//!
//! A tool for the app's records is the call of [`crate::app`] that REST makes.
//! Any other is a fixed GraphQL document executed against the live schema.
//! Both run with the caller's `AuthContext`, so the app's decisions, the
//! access token's scopes, and the audit/event paths are those of the call.
//! This module adds no authorization of its own — do not add a tool that goes
//! around them.

use std::{future::Future, pin::Pin};

use async_graphql::{Request, Variables};
use axum::{
    body::Bytes,
    extract::State,
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use serde_json::{json, Value};

use crate::{
    app,
    auth::{
        authenticate_token, require_listed_origin, token_from_headers, AuthContext, AuthTokenSource,
    },
    build_info,
    error::AppError,
    graphql::{auth::gql_error, AtomSchema},
    jobs,
    state::AppState,
};

const LATEST_PROTOCOL_VERSION: &str = "2025-06-18";
/// `2025-03-26` is deliberately absent: it requires servers to accept JSON-RPC
/// batches, which this transport does not (`2025-06-18` removed batching).
const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-06-18"];
pub(crate) const PROTOCOL_VERSION_HEADER: &str = "mcp-protocol-version";

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

pub async fn mcp_handler(
    Extension(schema): Extension<AtomSchema>,
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    // DNS-rebinding guard required by the transport spec: a browser-originated
    // request must come from a configured origin. Native clients send no Origin.
    if headers.contains_key(header::ORIGIN) {
        if let Err(err) = require_listed_origin(&headers, &state.config.cors_allowed_origins) {
            return err.into_response();
        }
    }
    // After initialization, clients repeat the negotiated version on every
    // request; the spec requires 400 for one this server does not speak. A
    // missing header (curl, the `initialize` request itself) is accepted.
    if let Some(version) = headers.get(PROTOCOL_VERSION_HEADER) {
        let supported = version
            .to_str()
            .is_ok_and(|version| SUPPORTED_PROTOCOL_VERSIONS.contains(&version));
        if !supported {
            return bad_message(
                Value::Null,
                INVALID_REQUEST,
                "unsupported MCP-Protocol-Version",
            );
        }
    }
    let auth = match authenticate(&state, &headers).await {
        Ok(auth) => auth,
        Err(err) => return unauthorized(&state, err),
    };

    let Ok(message) = serde_json::from_slice::<Value>(&body) else {
        return bad_message(Value::Null, PARSE_ERROR, "invalid JSON");
    };
    let (id, method, params) = match classify(&message) {
        Ok(Message::Request { id, method, params }) => (id, method, params),
        // Neither gets a JSON-RPC reply. This server sends no requests, so a
        // response can only be stale or stray; it is acknowledged and dropped.
        Ok(Message::Notification | Message::Response) => {
            return StatusCode::ACCEPTED.into_response()
        }
        Err(invalid) => return bad_message(invalid.id, INVALID_REQUEST, invalid.reason),
    };

    match method {
        "initialize" => rpc_result(id, initialize(params)),
        "ping" => rpc_result(id, json!({})),
        "tools/list" => rpc_result(
            id,
            json!({ "tools": TOOLS.iter().map(Tool::descriptor).collect::<Vec<_>>() }),
        ),
        "tools/call" => match call_tool(&schema, &state, auth, params).await {
            Ok(result) => rpc_result(id, result),
            Err(message) => rpc_error(id, INVALID_PARAMS, &message),
        },
        "prompts/list" => rpc_result(
            id,
            json!({ "prompts": PROMPTS.iter().map(Prompt::descriptor).collect::<Vec<_>>() }),
        ),
        "prompts/get" => match get_prompt(params) {
            Ok(result) => rpc_result(id, result),
            Err(message) => rpc_error(id, INVALID_PARAMS, &message),
        },
        _ => rpc_error(id, METHOD_NOT_FOUND, "method not found"),
    }
}

async fn authenticate(state: &AppState, headers: &HeaderMap) -> Result<AuthContext, AppError> {
    let token = match token_from_headers(headers)? {
        Some((token, AuthTokenSource::Authorization)) => token,
        Some((_, AuthTokenSource::Cookie)) | None => {
            return Err(AppError::unauthorized(
                "MCP requires an Authorization: Bearer token",
            ))
        }
    };
    authenticate_token(state, token).await
}

/// MCP clients start their auth flow from `WWW-Authenticate` on a 401.
fn unauthorized(state: &AppState, err: AppError) -> Response {
    let mut response = err.into_response();
    if response.status() == StatusCode::UNAUTHORIZED {
        let challenge = atom_domain::oauth::challenge(&state.config, "/mcp");
        let challenge = HeaderValue::from_str(&challenge)
            .unwrap_or_else(|_| HeaderValue::from_static("Bearer"));
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, challenge);
    }
    response
}

fn initialize(params: &Value) -> Value {
    let version = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .filter(|requested| SUPPORTED_PROTOCOL_VERSIONS.contains(requested))
        .unwrap_or(LATEST_PROTOCOL_VERSION);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": {}, "prompts": {} },
        "serverInfo": { "name": "atom", "version": build_info::VERSION },
    })
}

async fn call_tool(
    schema: &AtomSchema,
    state: &AppState,
    auth: AuthContext,
    params: &Value,
) -> Result<Value, String> {
    let (tool, args) = checked(params)?;
    let entity_id = auth.entity_id;
    let done = match &tool.run {
        Run::App(call) => (call(state, &auth, args).await).map_err(|e| gql_error(e).message),
        Run::Graphql {
            query,
            field,
            wrap_input,
        } => {
            let variables = match wrap_input {
                true => json!({ "input": args }),
                false => args,
            };
            let request = Request::new(*query)
                .variables(Variables::from_json(variables))
                .data(auth);
            let response = schema.execute(request).await;
            match response.errors.as_slice() {
                [] => {
                    let mut data = response.data.into_json().map_err(|err| err.to_string())?;
                    Ok(data[*field].take())
                }
                errors => {
                    let said: Vec<_> = errors.iter().map(|err| err.message.as_str()).collect();
                    Err(said.join("; "))
                }
            }
        }
    };
    // The calls write the audit/event rows, which do not say which surface
    // the call came through; this line is what ties them to an MCP tool.
    tracing::info!(
        tool = tool.name,
        entity_id = %entity_id,
        is_error = done.is_err(),
        "mcp tool call"
    );
    Ok(match done {
        Ok(value) => {
            let mut result = json!({
                "content": [{ "type": "text", "text": value.to_string() }],
                "isError": false,
            });
            // The spec types structuredContent as an object; lists and booleans
            // are carried by the text content alone.
            if value.is_object() {
                result["structuredContent"] = value;
            }
            result
        }
        // What went wrong (denied, not found, bad argument) is a tool execution
        // error: the model sees it and can correct itself.
        Err(message) => json!({
            "content": [{ "type": "text", "text": message }],
            "isError": true,
        }),
    })
}

/// The tool that `params` name and its arguments, which are what the tool
/// says it takes. Nothing runs before that: GraphQL ignores undeclared
/// variables, and an unsupported flag (e.g. dryRun) would silently run a write.
fn checked(params: &Value) -> Result<(&'static Tool, Value), String> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing tool name".to_string())?;
    let tool = TOOLS
        .iter()
        .find(|tool| tool.name == name)
        .ok_or_else(|| format!("unknown tool: {name}"))?;
    let args = match params.get("arguments") {
        None => json!({}),
        Some(args @ Value::Object(_)) => args.clone(),
        Some(_) => return Err("arguments must be an object".to_string()),
    };
    let input_schema = (tool.input_schema)();
    let validator = jsonschema::JSONSchema::options()
        .should_validate_formats(true)
        // The validator's default draft does not define the UUID format.
        .with_format("uuid", |value| uuid::Uuid::parse_str(value).is_ok())
        .compile(&input_schema)
        .map_err(|err| format!("invalid tool input schema: {err}"))?;
    if let Err(mut errors) = validator.validate(&args) {
        if let Some(error) = errors.next() {
            return Err(format!("invalid arguments: {error}"));
        }
    }
    Ok((tool, args))
}

/// One JSON-RPC 2.0 message, classified per the MCP base protocol. Nothing is
/// dispatched until the envelope is valid, so a malformed `tools/call` can
/// never run, nor be answered with an id the client cannot match.
#[derive(Debug, PartialEq)]
enum Message<'a> {
    Request {
        id: Value,
        method: &'a str,
        params: &'a Value,
    },
    /// `notifications/initialized`, `notifications/cancelled`, ...
    Notification,
    /// A reply to a server-initiated request.
    Response,
}

#[derive(Debug, PartialEq)]
struct InvalidMessage {
    /// The message's id when it was a valid one, else null.
    id: Value,
    reason: &'static str,
}

fn classify(message: &Value) -> Result<Message<'_>, InvalidMessage> {
    let invalid = |id: Option<&Value>, reason| InvalidMessage {
        id: id.cloned().unwrap_or(Value::Null),
        reason,
    };
    let Some(object) = message.as_object() else {
        return Err(invalid(None, "expected a single JSON-RPC message"));
    };
    // A request id must be a string or an integer; null is not allowed.
    let id = match object.get("id") {
        Some(id) if id.is_string() || id.is_i64() || id.is_u64() => Some(id),
        Some(_) => return Err(invalid(None, "id must be a string or an integer")),
        None => None,
    };
    if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(invalid(id, "jsonrpc must be \"2.0\""));
    }
    match (object.get("method"), id) {
        (Some(Value::String(method)), id) => {
            let params = match object.get("params") {
                None => &Value::Null,
                Some(params @ Value::Object(_)) => params,
                Some(_) => return Err(invalid(id, "params must be an object")),
            };
            Ok(match id {
                Some(id) => Message::Request {
                    id: id.clone(),
                    method,
                    params,
                },
                None => Message::Notification,
            })
        }
        (Some(_), id) => Err(invalid(id, "method must be a string")),
        (None, Some(_)) if object.contains_key("result") != object.contains_key("error") => {
            Ok(Message::Response)
        }
        (None, id) => Err(invalid(id, "expected a request, notification, or response")),
    }
}

/// A message rejected before dispatch: HTTP 400 carrying a JSON-RPC error, as
/// the transport spec asks for input the server cannot accept.
fn bad_message(id: Value, code: i64, message: &str) -> Response {
    let mut response = rpc_error(id, code, message);
    *response.status_mut() = StatusCode::BAD_REQUEST;
    response
}

fn rpc_result(id: Value, result: Value) -> Response {
    Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
}

fn rpc_error(id: Value, code: i64, message: &str) -> Response {
    Json(json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    }))
    .into_response()
}

/// What a tool does to state, surfaced to clients as MCP tool annotations so
/// they can auto-approve reads and confirm writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    Read,
    /// Changes records, relationships or access. Advertise conservatively.
    Write,
}

struct Tool {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    input_schema: fn() -> Value,
    access: Access,
    run: Run,
}

/// What a tool does with its arguments, on the caller's behalf.
enum Run {
    /// A call for the app's records, with the arguments as its request.
    App(AppCall),
    /// A GraphQL document, with the arguments as its variables.
    Graphql {
        query: &'static str,
        /// Top-level response field returned as the tool result.
        field: &'static str,
        /// Pass the arguments as `{ "input": arguments }` (input-object operations).
        wrap_input: bool,
    },
}

type AppCall = for<'a> fn(
    &'a AppState,
    &'a AuthContext,
    Value,
) -> Pin<Box<dyn Future<Output = Result<Value, AppError>> + Send + 'a>>;

/// The call of this name in [`crate::app`].
macro_rules! app_call {
    ($call:ident) => {
        app_call!(app::$call)
    };
    ($module:ident::$call:ident) => {
        Run::App(|state, auth, args| {
            Box::pin(async move {
                let req = serde_json::from_value(args)
                    .map_err(|e| AppError::bad_request(format!("invalid arguments: {e}")))?;
                let done = json!($module::$call(state, auth, req).await?);
                // What has nothing to answer was done.
                Ok(if done.is_null() { json!(true) } else { done })
            })
        })
    };
}

impl Tool {
    fn descriptor(&self) -> Value {
        let annotations = match self.access {
            Access::Read => json!({ "readOnlyHint": true }),
            Access::Write => json!({ "readOnlyHint": false, "destructiveHint": true }),
        };
        json!({
            "name": self.name,
            "title": self.title,
            "description": self.description,
            "inputSchema": (self.input_schema)(),
            "annotations": annotations,
        })
    }
}

const TOOLS: &[Tool] = &[
    // Application data and access. JSON arguments match the REST payload.
    Tool {
        name: "app_models",
        title: "App models",
        description: "Discover the running app’s models and fields.",
        input_schema: || object_schema(json!({}), &[]),
        access: Access::Read,
        run: Run::App(|state, auth, _| Box::pin(app::models(state, auth))),
    },
    Tool {
        name: "app_list",
        title: "App list",
        description: "List authorized records, a page at a time. For one record by id, call app_get.",
        input_schema: || {
            app_schema(
                json!({
                "model": {"type":"string","description":"Model name from app_models."},
                "filters": filters(),
                "search": {"type":"string","description":"Words to find in the text fields the caller may read."},
                "sort": object_schema(json!({"field":{"type":"string"},"desc":{"type":"boolean"}}), &["field"]),
                "joins": names("Reference fields whose records come along."),
                "fields": names("The fields to return, `customer.name` for another record's. All without it."),
                "related": related(),
                "sets": names("Sets whose members come with each record, by id: 100 at most of each. Null for one you may not read."),
                "actions": names("Say which of these you may do with each record: `update`, `delete`, `update.title` or an action of the app's own. The answer has them in `allowed`, by record id."),
                "limit": {"type":"integer","minimum":1},
                "after": object_schema(json!({"id":uuid("From the `next` of the page before."),"sort":{}}), &["id"]),
                "total": {"type":"boolean"}
                }),
                &["model"],
            )
        },
        access: Access::Read,
        run: app_call!(list),
    },
    Tool {
        name: "app_summary",
        title: "App summary",
        description: "Count the records you may read, in groups, and add up their numbers. Use it for totals and reports, and not a walk through every page of app_list. Values you may not read are in no sum.",
        input_schema: || {
            app_schema(
                json!({
                "model": {"type":"string","description":"Model name from app_models."},
                "filters": filters(),
                "search": {"type":"string","description":"Words to find in the text fields the caller may read."},
                "by": names("One group for each value of these, `customer.region` through a reference. One group of all without it."),
                "sum": names("Numbers to add up."),
                "avg": names("Numbers to take the average of."),
                "min": names("Numbers or times to find the least of."),
                "max": names("Numbers or times to find the most of."),
                "sort": object_schema(json!({"field":{"type":"string","description":"`count`, `sum.price`, or a field of `by`."},"desc":{"type":"boolean"}}), &["field"]),
                "limit": {"type":"integer","minimum":1,"description":"How many groups."}
                }),
                &["model"],
            )
        },
        access: Access::Read,
        run: app_call!(summary),
    },
    Tool {
        name: "app_get",
        title: "App get",
        description: "Read one record by id. One you may not read is not found.",
        input_schema: || {
            app_schema(
                json!({
                "model": {"type":"string","description":"Model name from app_models."},
                "id": uuid("Record id."),
                "joins": names("Reference fields whose records come along."),
                "fields": names("The fields to return. All without it."),
                "related": related(),
                "sets": names("Sets whose members come along, by id: 100 at most of each. Null for one you may not read.")
                }),
                &["model", "id"],
            )
        },
        access: Access::Read,
        run: app_call!(get),
    },
    Tool {
        name: "app_create_grant",
        title: "App create grant",
        description:
            "Share a record using exactly one template or role_id and one principal or group.",
        input_schema: || grant_schema(),
        access: Access::Write,
        run: app_call!(create_grant),
    },
    Tool {
        name: "app_list_grants",
        title: "App list grants",
        description: "List grants on a record. Requires manage_access.",
        input_schema: || {
            app_schema(
                json!({
                "resource_type": {"type":"string"},
                "resource_id": uuid("Record id.")
                }),
                &["resource_type", "resource_id"],
            )
        },
        access: Access::Read,
        run: app_call!(list_grants),
    },
    Tool {
        name: "app_holders",
        title: "App holders",
        description: "List callers who may perform an action. Requires manage_access.",
        input_schema: || {
            app_schema(
                json!({
                "model": {"type":"string","description":"Model name from app_models."},
                "id": uuid("Record id."),
                "action": {"type":"string"},
                "after": uuid("Last caller id."),
                "limit": {"type":"integer","minimum":1}
                }),
                &["model", "id", "action"],
            )
        },
        access: Access::Read,
        run: app_call!(holders),
    },
    Tool {
        name: "app_delete_grant",
        title: "App delete grant",
        description: "Revoke a grant by its id.",
        input_schema: || {
            app_schema(
                json!({
                "id": uuid("Record id.")
                }),
                &["id"],
            )
        },
        access: Access::Write,
        run: app_call!(delete_grant),
    },
    Tool {
        name: "app_create_role",
        title: "App create role",
        description: "Bundle grant templates into a custom role.",
        input_schema: || {
            app_schema(
                json!({
                "name": {"type":"string"},
                "templates": {"type":"array","items":{"type":"string"},"minItems":1}
                }),
                &["name", "templates"],
            )
        },
        access: Access::Write,
        run: app_call!(create_role),
    },
    Tool {
        name: "app_delete_role",
        title: "App delete role",
        description: "Delete a custom role and its grants.",
        input_schema: || {
            app_schema(
                json!({
                "id": uuid("Record id.")
                }),
                &["id"],
            )
        },
        access: Access::Write,
        run: app_call!(delete_role),
    },
    Tool {
        name: "app_check",
        title: "App check",
        description: "Check your own access to a record.",
        input_schema: || {
            app_schema(
                json!({
                "model": {"type":"string","description":"Model name from app_models."},
                "id": uuid("Record id."),
                "action": {"type":"string"},
                "context": {"type":"object","additionalProperties":{"type":"string"}}
                }),
                &["model", "id", "action"],
            )
        },
        access: Access::Read,
        run: app_call!(check),
    },
    Tool {
        name: "app_create",
        title: "App create",
        description: "Create a record and return its id.",
        input_schema: || {
            app_schema(
                json!({
                "model": {"type":"string","description":"Model name from app_models."},
                "values": {"type":"object","description":"Fields and their new values."},
                "retry_key": retry_key()
                }),
                &["model", "values"],
            )
        },
        access: Access::Write,
        run: app_call!(create),
    },
    Tool {
        name: "app_update",
        title: "App update",
        description: "Change fields of a record and return its id.",
        input_schema: || {
            app_schema(
                json!({
                "model": {"type":"string","description":"Model name from app_models."},
                "id": uuid("Record id."),
                "expected_revision": {"type":"integer","description":"The record's revision as you read it. Required when app_models marks a field of the model as its revision."},
                "values": {"type":"object","description":"Fields and their new values. {\"add\": -1} adds to the number the record holds, with no need to read it first: for a field that app_models gives as `adds`."},
                "retry_key": retry_key()
                }),
                &["model", "id", "values"],
            )
        },
        access: Access::Write,
        run: app_call!(update),
    },
    Tool {
        name: "app_delete",
        title: "App delete",
        description: "Delete a record by id.",
        input_schema: || {
            app_schema(
                json!({
                "model": {"type":"string","description":"Model name from app_models."},
                "id": uuid("Record id."),
                "expected_revision": {"type":"integer","description":"The record's revision as you read it. Required when app_models marks a field of the model as its revision."},
                "retry_key": retry_key()
                }),
                &["model", "id"],
            )
        },
        access: Access::Write,
        run: app_call!(delete),
    },
    Tool {
        name: "app_write",
        title: "App write",
        description: "Make several writes, all of them or none, in order: a record and its parts, say. Name a record that an earlier write created as {\"created\": 0}, by that write's place, in id, member or a value.",
        input_schema: || {
            let named = json!({"anyOf":[uuid("Record id."),object_schema(json!({"created":{"type":"integer","minimum":0}}), &["created"])]});
            app_schema(
                json!({
                "writes": {"type":"array","minItems":1,"maxItems":atom_app::MAX_WRITES,"items":object_schema(json!({
                    "op": {"enum":["create","update","delete","members"],"description":"Takes the fields of app_create, app_update, app_delete or app_members."},
                    "model": {"type":"string","description":"Model name from app_models."},
                    "id": named,
                    "expected_revision": {"type":"integer"},
                    "values": {"type":"object"},
                    "field": {"type":"string"},
                    "member": named,
                    "remove": {"type":"boolean"}
                    }), &["op", "model"])},
                "retry_key": retry_key()
                }),
                &["writes"],
            )
        },
        access: Access::Write,
        run: app_call!(write),
    },
    Tool {
        name: "app_execute",
        title: "App execute",
        description: "Run one of the app's own operations on a record, such as Item.reserve: its code reads and writes several records, all of it or none. One that app_models marks as a `function` may also call other services, and what it did stays when it fails. app_models lists the operations, with what each takes and its result. The ids of records in it are read with app_get.",
        input_schema: || {
            app_schema(
                json!({
                "operation": {"type":"string","description":"Its name from app_models: Item.reserve."},
                "id": uuid("The record it is called on."),
                "input": {"type":"object","description":"What the operation takes, by name."},
                "retry_key": retry_key()
                }),
                &["operation", "id"],
            )
        },
        access: Access::Write,
        run: app_call!(execute),
    },
    Tool {
        name: "app_jobs",
        title: "App jobs",
        description: "List the app's jobs that wait, run or failed, each with its record and what went wrong last. A job runs one of the app's operations or functions later, or is the work of a server of its own: it has no operation then. Those that are done are in the audit log. Needs a platform role that reads Atom.",
        input_schema: || {
            object_schema(
                json!({
                "job": {"type":"string","description":"Only this job, by its name in proton.toml."},
                "failed": {"type":"boolean","description":"Only those that failed, or only those that did not."},
                "limit": {"type":"integer","minimum":1,"maximum":200},
                "offset": {"type":"integer","minimum":0}
                }),
                &[],
            )
        },
        access: Access::Read,
        run: app_call!(jobs::list),
    },
    Tool {
        name: "app_retry_job",
        title: "App retry job",
        description: "Run a job that failed again, now that its cause is gone: app_jobs says what that was. Needs the platform role that manages Atom.",
        input_schema: || {
            object_schema(
                json!({
                "job": {"type":"string","description":"Its name from app_jobs."},
                "id": uuid("The record it is on.")
                }),
                &["job", "id"],
            )
        },
        access: Access::Write,
        run: app_call!(jobs::retry),
    },
    Tool {
        name: "app_list_members",
        title: "App list members",
        description: "List the ids in a set field of a record, a page at a time. For what they are, call app_list on the set's target with an id filter with op in.",
        input_schema: || {
            app_schema(
                json!({
                "model": {"type":"string","description":"Model name from app_models."},
                "id": uuid("Record id."),
                "field": {"type":"string","description":"One of the model's sets in app_models."},
                "after": uuid("Last member id."),
                "limit": {"type":"integer","minimum":1}
                }),
                &["model", "id", "field"],
            )
        },
        access: Access::Read,
        run: app_call!(list_members),
    },
    Tool {
        name: "app_members",
        title: "App members",
        description: "Add a member to a set field or remove it with remove=true.",
        input_schema: || {
            app_schema(
                json!({
                "model": {"type":"string","description":"Model name from app_models."},
                "id": uuid("Record id."),
                "expected_revision": {"type":"integer","description":"The record's revision as you read it. Required when app_models marks a field of the model as its revision."},
                "field": {"type":"string"},
                "member": uuid("Member id."),
                "remove": {"type":"boolean"},
                "retry_key": retry_key()
                }),
                &["model", "id", "field", "member"],
            )
        },
        access: Access::Write,
        run: app_call!(members),
    },
    Tool {
        name: "app_explain",
        title: "App explain",
        description: "Explain your own access to a record.",
        input_schema: || {
            app_schema(
                json!({
                "model": {"type":"string","description":"Model name from app_models."},
                "id": uuid("Record id."),
                "action": {"type":"string"},
                "context": {"type":"object","additionalProperties":{"type":"string"}}
                }),
                &["model", "id", "action"],
            )
        },
        access: Access::Read,
        run: app_call!(explain),
    },
    Tool {
        name: "app_access",
        title: "App access",
        description: "All that you may do with a record and with each of its fields, and why. \
                      For another, given `subject_id`, without why.",
        input_schema: || {
            app_schema(
                json!({
                "model": {"type":"string","description":"Model name from app_models."},
                "id": uuid("Record id."),
                "subject_id": uuid("Whose access, when not your own: needs check_access.")
                }),
                &["model", "id"],
            )
        },
        access: Access::Read,
        run: app_call!(access),
    },
    // --- Authorization -----------------------------------------------------
    Tool {
        name: "authz_check",
        title: "Check access",
        description: "Ask whether a subject may perform an action on one record of the \
                      app's model, as the app's rules decide. Returns allowed plus a \
                      reason.",
        input_schema: authz_input_schema,
        access: Access::Read,
        run: Run::Graphql {
            query: "mutation McpAuthzCheck($input: AuthzCheckInput!) { \
                authzCheck(input: $input) { allowed reason } }",
            field: "authzCheck",
            wrap_input: true,
        },
    },
    Tool {
        name: "authz_explain",
        title: "Explain access decision",
        description: "Like authz_check, but also returns each step of the decision: \
                      the tenant guard, and every allow and deny of the rule with \
                      whether it holds. Use it to find out why access is allowed or \
                      denied.",
        input_schema: authz_input_schema,
        access: Access::Read,
        run: Run::Graphql {
            query: "mutation McpAuthzExplain($input: AuthzCheckInput!) { \
                authzExplain(input: $input) { allowed steps { kind rule holds } } }",
            field: "authzExplain",
            wrap_input: true,
        },
    },
    Tool {
        name: "authz_bulk_check",
        title: "Check access in bulk",
        description: "Run up to 20 authz_check questions in one call, e.g. which of \
                      several subjects may perform an action, or which of several \
                      actions one subject may perform. Results are in input order.",
        input_schema: authz_bulk_input_schema,
        access: Access::Read,
        run: Run::Graphql {
            query: "mutation McpAuthzBulkCheck($checks: [AuthzCheckInput!]!) { \
                authzBulkCheck(input: $checks) { allowed reason } }",
            field: "authzBulkCheck",
            wrap_input: false,
        },
    },
    Tool {
        name: "authorized_object_ids",
        title: "List what a subject can access",
        description: "The reverse of authz_check: list the ids of the records of one of \
                      the app's models that a subject may perform an action on. Page \
                      with limit, and after set to the previous page's nextAfter.",
        input_schema: authorized_object_ids_input_schema,
        access: Access::Read,
        run: Run::Graphql {
            query: "query McpAuthorizedObjectIds($input: AuthorizedObjectIdsInput!) { \
                authorizedObjectIds(input: $input) { ids nextAfter } }",
            field: "authorizedObjectIds",
            wrap_input: true,
        },
    },
    // --- Entities ----------------------------------------------------------
    Tool {
        name: "list_entities",
        title: "List entities",
        description: "List identities (humans, devices, services, workloads, applications) \
                      visible to the caller, with optional search and filters. Paginate \
                      with limit/offset; the result includes the total match count.",
        input_schema: list_entities_input_schema,
        access: Access::Read,
        run: Run::Graphql {
            query: "query McpListEntities($q: String, $kind: EntityKind, $tenantId: ID, \
                $status: EntityStatus, $limit: Int, $offset: Int) { \
                entities(q: $q, kind: $kind, tenantId: $tenantId, status: $status, \
                limit: $limit, offset: $offset) { total items { id kind name alias \
                externalId tenantId status attributes createdAt } } }",
            field: "entities",
            wrap_input: false,
        },
    },
    Tool {
        name: "get_entity",
        title: "Get entity",
        description: "Fetch one identity by id, including its attributes.",
        input_schema: id_input_schema,
        access: Access::Read,
        run: Run::Graphql {
            query: "query McpGetEntity($id: ID!) { entity(id: $id) { id kind name alias \
                externalId tenantId status attributes \
                createdAt updatedAt managedBy } }",
            field: "entity",
            wrap_input: false,
        },
    },
    // --- Resources ---------------------------------------------------------
    // --- Tenants and groups ------------------------------------------------
    Tool {
        name: "list_tenants",
        title: "List tenants",
        description: "List tenants visible to the caller, with optional search and status \
                      filter. Paginate with limit/offset.",
        input_schema: list_tenants_input_schema,
        access: Access::Read,
        run: Run::Graphql {
            query: "query McpListTenants($q: String, $status: TenantStatus, $limit: Int, \
                $offset: Int) { tenants(q: $q, status: $status, limit: $limit, \
                offset: $offset) { total items { id name alias status tags attributes \
                createdAt } } }",
            field: "tenants",
            wrap_input: false,
        },
    },
    // --- Roles -------------------------------------------------------------
    // --- Audit -------------------------------------------------------------
    Tool {
        name: "list_audit_logs",
        title: "Search audit log",
        description: "Search the compliance audit trail (logins, authz checks, credential \
                      and certificate operations, updates, deletes). Newest first. Filter \
                      by actor, target, event name, outcome, and time range.",
        input_schema: list_audit_logs_input_schema,
        access: Access::Read,
        run: Run::Graphql {
            query: "query McpListAuditLogs($actorEntityId: ID, $tenantId: ID, \
                $targetKind: String, $targetId: ID, $event: String, \
                $outcome: AuditOutcome, $from: String, $to: String, $limit: Int, \
                $offset: Int) { auditLogs(actorEntityId: $actorEntityId, \
                tenantId: $tenantId, targetKind: $targetKind, targetId: $targetId, \
                event: $event, outcome: $outcome, from: $from, to: $to, limit: $limit, \
                offset: $offset) { total items { id actorEntityId tenantId targetKind \
                targetId event outcome details createdAt } } }",
            field: "auditLogs",
            wrap_input: false,
        },
    },
    // --- Hygiene (platform administrators) ---------------------------------
    Tool {
        name: "expiring_credentials",
        title: "List expiring credentials",
        description: "List active credentials (access tokens, certificates, shared keys, \
                      passwords) that expire within the given number of days or have \
                      already expired, soonest first. Metadata only; secrets are never \
                      returned. Platform administrators only.",
        input_schema: expiring_credentials_input_schema,
        access: Access::Read,
        run: Run::Graphql {
            query: "query McpExpiringCredentials($days: Int, $entityId: ID, \
                $kind: CredentialKind, $limit: Int, $offset: Int) { \
                expiringCredentials(days: $days, entityId: $entityId, kind: $kind, \
                limit: $limit, offset: $offset) { id entityId kind identifier status \
                expiresAt createdAt } }",
            field: "expiringCredentials",
            wrap_input: false,
        },
    },
];

fn app_schema(mut fields: Value, required: &[&str]) -> Value {
    fields["tenant_id"] = uuid("Tenant for this operation. Defaults to the caller's home tenant.");
    object_schema(fields, required)
}

fn app_ref() -> Value {
    object_schema(
        json!({"type":{"type":"string"},"id":uuid("Record or principal id.")}),
        &["type", "id"],
    )
}

fn grant_schema() -> Value {
    let mut schema = app_schema(
        json!({
        "resource": app_ref(),
        "principal": app_ref(),
        "group": app_ref(),
        "role_id": uuid("Custom role id."),
        "template": {"type":"string"},
        "expires_at": {"type":"integer","description":"Unix seconds."}
        }),
        &["resource"],
    );
    schema["allOf"] = json!([
        {"oneOf":[{"required":["template"]},{"required":["role_id"]}]},
        {"oneOf":[{"required":["principal"]},{"required":["group"]}]}
    ]);
    schema
}

fn object_schema(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

fn uuid(description: &str) -> Value {
    json!({ "type": "string", "format": "uuid", "description": description })
}

fn names(description: &str) -> Value {
    json!({ "type": "array", "items": { "type": "string" }, "description": description })
}

fn filters() -> Value {
    json!({ "type": "array", "items": object_schema(json!({"field":{"type":"string"},"op":{"enum":["eq","ne","lt","le","gt","ge","in","is_null","not_null","has"]},"value":{},"values":{"type":"array"},"filters":{"type":"array","items":{"type":"object"},"description":"For `has`: what one and the same record of a set or a reverse must be, all of it."}}), &["field","op"]) })
}

/// Records that come with each record. Nested ones take the same.
fn related() -> Value {
    json!({
        "type": "array",
        "description": "Records that belong to each record: of a set, or of a reverse. Prefer it to a list for each record.",
        "items": object_schema(json!({
            "field": {"type":"string","description":"The set or the reverse, `service.staff` through a reference."},
            "as": {"type":"string","description":"Its name in the answer."},
            "filters": filters(),
            "search": {"type":"string"},
            "sort": object_schema(json!({"field":{"type":"string"},"desc":{"type":"boolean"}}), &["field"]),
            "joins": names("Reference fields whose records come along."),
            "fields": names("The fields to return. All without it."),
            "related": {"type":"array","items":{"type":"object"},"description":"Records that belong to these, asked for in the same way."},
            "sets": names("Sets whose members come with each of them, by id."),
            "limit": {"type":"integer","minimum":1,"description":"How many for each record. Defaults to 10."}
        }), &["field"])
    })
}

fn retry_key() -> Value {
    json!({ "type": "string", "minLength": 1, "maxLength": 200, "description": "A name of your own for this request, such as a new UUID. Send the same again under it when you got no answer: it is made once." })
}

fn limit() -> Value {
    json!({ "type": "integer", "minimum": 1, "description": "Page size. Defaults to 20." })
}

fn offset() -> Value {
    json!({ "type": "integer", "minimum": 0 })
}

/// `tenantId` for tools whose gate checks the platform scope when it is
/// omitted: a tenant-scoped token is refused without it, and a model that is
/// not told so gives up or guesses.
fn gated_tenant() -> Value {
    uuid(
        "Tenant to look in. Required unless the caller has platform-wide access: \
         a tenant-scoped token is refused (`forbidden`) without it.",
    )
}

fn id_input_schema() -> Value {
    object_schema(json!({ "id": uuid("Object id.") }), &["id"])
}

fn authz_input_schema() -> Value {
    object_schema(
        json!({
            "subjectId": uuid("Entity whose access is being checked."),
            "model": {
                "type": "string",
                "description": "The app's model the record belongs to, e.g. `Tenant`, \
                                `Human`, `File`.",
            },
            "id": uuid("The record to check against."),
            "action": {
                "type": "string",
                "description": "The app's action, e.g. `read`, `update`, `delete`.",
            },
            "tenantId": gated_tenant(),
            "context": {
                "type": "object",
                "additionalProperties": { "type": "string" },
                "description": "Request attributes the app declares on the action.",
            },
        }),
        &["subjectId", "model", "id", "action"],
    )
}

fn list_entities_input_schema() -> Value {
    object_schema(
        json!({
            "q": { "type": "string", "description": "Free-text search." },
            "kind": {
                "type": "string",
                "enum": ["human", "device", "service", "workload", "application", "agent"],
            },
            "tenantId": uuid("Only entities in this tenant."),
            "status": { "type": "string", "enum": ["active", "inactive", "suspended"] },
            "limit": limit(),
            "offset": offset(),
        }),
        &[],
    )
}

fn list_tenants_input_schema() -> Value {
    object_schema(
        json!({
            "q": { "type": "string", "description": "Free-text search." },
            "status": {
                "type": "string",
                "enum": ["active", "inactive", "frozen", "deleted"],
            },
            "limit": limit(),
            "offset": offset(),
        }),
        &[],
    )
}

fn list_audit_logs_input_schema() -> Value {
    object_schema(
        json!({
            "actorEntityId": uuid("Entity that performed the action."),
            "tenantId": gated_tenant(),
            "targetKind": { "type": "string", "description": "e.g. `entity`, `credential`." },
            "targetId": uuid("Object the event is about."),
            "event": { "type": "string", "description": "Event name, e.g. `auth.login`." },
            "outcome": { "type": "string", "enum": ["allow", "deny", "error"] },
            "from": { "type": "string", "format": "date-time", "description": "RFC 3339." },
            "to": { "type": "string", "format": "date-time", "description": "RFC 3339." },
            "limit": limit(),
            "offset": offset(),
        }),
        &[],
    )
}

fn authz_bulk_input_schema() -> Value {
    object_schema(
        json!({
            "checks": {
                "type": "array",
                "items": authz_input_schema(),
                "minItems": 1,
                "maxItems": 20,
            },
        }),
        &["checks"],
    )
}

fn authorized_object_ids_input_schema() -> Value {
    object_schema(
        json!({
            "subjectId": uuid("Entity whose access is being listed."),
            "model": {
                "type": "string",
                "description": "The app's model to list, e.g. `Human`, `File`.",
            },
            "action": {
                "type": "string",
                "description": "The app's action, e.g. `read`, `update`.",
            },
            "tenantId": gated_tenant(),
            "limit": limit(),
            "after": uuid("The previous page's nextAfter."),
        }),
        &["subjectId", "model", "action"],
    )
}

fn expiring_credentials_input_schema() -> Value {
    object_schema(
        json!({
            "days": {
                "type": "integer",
                "minimum": 1,
                "description": "Look-ahead window in days. Defaults to 30.",
            },
            "entityId": uuid("Only this entity's credentials."),
            "kind": {
                "type": "string",
                "enum": ["password", "access_token", "certificate", "shared_key"],
            },
            "limit": limit(),
            "offset": offset(),
        }),
        &[],
    )
}

/// A ready-made workflow the user can pick from the client's prompt menu. It
/// only produces text for the user's own model; the tools it names still run
/// under the caller's token, one call at a time.
struct Prompt {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    arguments: &'static [PromptArgument],
    render: fn(&PromptArgs) -> String,
}

struct PromptArgument {
    name: &'static str,
    description: &'static str,
    required: bool,
}

impl Prompt {
    fn descriptor(&self) -> Value {
        let arguments = self
            .arguments
            .iter()
            .map(|arg| {
                json!({
                    "name": arg.name,
                    "description": arg.description,
                    "required": arg.required,
                })
            })
            .collect::<Vec<_>>();
        json!({
            "name": self.name,
            "title": self.title,
            "description": self.description,
            "arguments": arguments,
        })
    }
}

/// Arguments of a `prompts/get` call. The spec makes every value a string;
/// blank counts as absent.
struct PromptArgs<'a>(&'a serde_json::Map<String, Value>);

impl PromptArgs<'_> {
    fn get(&self, name: &str) -> Option<&str> {
        self.0
            .get(name)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    /// A required argument; `get_prompt` has already checked it is present.
    fn value(&self, name: &str) -> &str {
        self.get(name).unwrap_or_default()
    }
}

fn get_prompt(params: &Value) -> Result<Value, String> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing prompt name".to_string())?;
    let prompt = PROMPTS
        .iter()
        .find(|prompt| prompt.name == name)
        .ok_or_else(|| format!("unknown prompt: {name}"))?;
    let empty = serde_json::Map::new();
    let args = match params.get("arguments") {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(args)) => args,
        Some(_) => return Err("arguments must be an object".to_string()),
    };
    let args = PromptArgs(args);
    if let Some(missing) = prompt
        .arguments
        .iter()
        .find(|arg| arg.required && args.get(arg.name).is_none())
    {
        return Err(format!("missing required argument: {}", missing.name));
    }
    Ok(json!({
        "description": prompt.description,
        "messages": [{
            "role": "user",
            "content": { "type": "text", "text": (prompt.render)(&args) },
        }],
    }))
}

const PROMPTS: &[Prompt] = &[
    Prompt {
        name: "why_denied",
        title: "Explain an access decision",
        description: "Investigate why a subject is or is not allowed to perform an action \
                      on an object, and what the smallest fix would be.",
        arguments: &[
            PromptArgument {
                name: "subjectId",
                description: "Entity whose access is in question.",
                required: true,
            },
            PromptArgument {
                name: "action",
                description: "Action name, e.g. `read`.",
                required: true,
            },
            PromptArgument {
                name: "model",
                description: "The app's model the record belongs to, e.g. `Tenant`, `File`.",
                required: true,
            },
            PromptArgument {
                name: "id",
                description: "The record's id.",
                required: true,
            },
            PromptArgument {
                name: "tenantId",
                description: "The tenant the request is in, if any.",
                required: false,
            },
        ],
        render: render_why_denied,
    },
    Prompt {
        name: "credential_hygiene",
        title: "Check credential hygiene",
        description: "Find expiring and expired credentials, failing credential logins, and \
                      orphaned assignments. Needs platform administrator access.",
        arguments: &[PromptArgument {
            name: "days",
            description: "Look-ahead window in days. Defaults to 30.",
            required: false,
        }],
        render: render_credential_hygiene,
    },
];

fn render_why_denied(args: &PromptArgs) -> String {
    let subject = args.value("subjectId");
    let action = args.value("action");
    let model = args.value("model");
    let id = args.value("id");
    let target = format!("{model} {id}");
    let object_args = match args.get("tenantId") {
        Some(tenant) => format!("model `{model}`, id {id} and tenantId {tenant}"),
        None => format!("model `{model}` and id {id}"),
    };
    format!(
        "Find out whether entity {subject} may `{action}` on {target}, and why.

1. Call authz_explain with subjectId {subject}, action `{action}` and {object_args}. \
If you are not allowed to call it, use authz_check with the same arguments and work \
from its reason in the steps below.
2. If access is allowed, name the allow step that holds and what the subject holds that \
satisfies it: a role in the tenant, a platform role, or a grant.
3. If access is denied, say which step fails: the tenant guard, no allow holding, a deny \
holding, or an inactive subject or tenant. Say what the subject would need: a role in \
the tenant, a platform role, a grant, or an active entity or tenant.
4. Suggest the smallest change that would give the expected outcome, and who would \
need to make it.

This is an investigation only: do not call any tool that changes access."
    )
}

fn render_credential_hygiene(args: &PromptArgs) -> String {
    let days = args.get("days").unwrap_or("30");
    format!(
        "Check credential hygiene for the next {days} days. This is read-only: do not \
change anything.

1. Call expiring_credentials with days {days} and page through all results. Group them \
by owner (get_entity for names) and by kind. Call out credentials that have already \
expired but are still active.
2. Call list_audit_logs with event `auth.credential_authenticate` and outcome `deny` for \
the last 7 days (the `from` filter, RFC 3339) to spot credentials that keep failing.

Report what needs renewal, by date and owner, and what needs cleaning up."
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::graphql::schema::{build_schema, tests::test_state};

    #[test]
    fn a_tool_takes_only_what_it_says() {
        for tool in TOOLS.iter().filter(|t| t.access == Access::Write) {
            let valid = sample(&(tool.input_schema)());
            let mut unsupported = valid.clone();
            unsupported["dryRun"] = json!(true);
            for args in [unsupported, json!({}), Value::Null, json!([])] {
                let params = json!({ "name": tool.name, "arguments": args });
                assert!(checked(&params).is_err(), "{} took {params}", tool.name);
            }
        }
        let id = uuid::Uuid::new_v4().to_string();
        for (name, args) in [
            ("get_entity", json!({"id": 42})),
            ("get_entity", json!({"id": "not-a-uuid"})),
            ("list_entities", json!({"kind": "invalid"})),
            ("list_entities", json!({"limit": 0})),
            ("list_entities", json!({"offset": -1})),
            ("list_entities", json!({"limit": 1.5})),
            ("list_audit_logs", json!({"from": "yesterday"})),
            ("authz_bulk_check", json!({"checks": []})),
            (
                "authz_bulk_check",
                json!({"checks": vec![json!({"subjectId": id, "action": "read"}); 21]}),
            ),
            (
                "authz_bulk_check",
                json!({"checks": [{"subjectId": id, "action": "read", "dryRun": true}]}),
            ),
        ] {
            let params = json!({ "name": name, "arguments": args });
            assert!(checked(&params).is_err(), "{name} accepted {args}");
        }
        for tool in TOOLS {
            let params = json!({ "name": tool.name, "arguments": sample(&(tool.input_schema)()) });
            assert!(checked(&params).is_ok(), "{}", tool.name);
        }
    }

    #[test]
    fn initialize_echoes_a_supported_version_and_falls_back_otherwise() {
        let reply = initialize(&json!({ "protocolVersion": "2025-06-18" }));
        assert_eq!(reply["protocolVersion"], "2025-06-18");

        // 2025-03-26 requires batch support this transport lacks.
        let reply = initialize(&json!({ "protocolVersion": "2025-03-26" }));
        assert_eq!(reply["protocolVersion"], LATEST_PROTOCOL_VERSION);

        let reply = initialize(&json!({ "protocolVersion": "1999-01-01" }));
        assert_eq!(reply["protocolVersion"], LATEST_PROTOCOL_VERSION);
    }

    #[test]
    fn classify_accepts_only_valid_json_rpc_envelopes() {
        let request = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/list" });
        assert_eq!(
            classify(&request),
            Ok(Message::Request {
                id: json!(7),
                method: "tools/list",
                params: &Value::Null,
            })
        );
        let string_id = json!({ "jsonrpc": "2.0", "id": "a", "method": "ping", "params": {} });
        assert!(matches!(classify(&string_id), Ok(Message::Request { .. })));
        assert_eq!(
            classify(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })),
            Ok(Message::Notification)
        );
        assert_eq!(
            classify(&json!({ "jsonrpc": "2.0", "id": 1, "result": {} })),
            Ok(Message::Response)
        );
        assert_eq!(
            classify(&json!({ "jsonrpc": "2.0", "id": 1, "error": { "code": 1, "message": "x" } })),
            Ok(Message::Response)
        );

        // Rejected, never dispatched. The id is echoed only when it is valid.
        for (message, id) in [
            (json!({}), Value::Null),
            (json!([]), Value::Null),
            (json!({ "id": 1, "method": "tools/call" }), json!(1)),
            (
                json!({ "jsonrpc": "1.0", "id": 1, "method": "tools/call" }),
                json!(1),
            ),
            (
                json!({ "jsonrpc": "2.0", "id": null, "method": "tools/call" }),
                Value::Null,
            ),
            (
                json!({ "jsonrpc": "2.0", "id": 1.5, "method": "tools/call" }),
                Value::Null,
            ),
            (
                json!({ "jsonrpc": "2.0", "id": {}, "method": "tools/call" }),
                Value::Null,
            ),
            (json!({ "jsonrpc": "2.0", "id": 1, "method": 3 }), json!(1)),
            (
                json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": [] }),
                json!(1),
            ),
            (json!({ "jsonrpc": "2.0", "id": 1 }), json!(1)),
            (
                json!({ "jsonrpc": "2.0", "id": 1, "result": {}, "error": {} }),
                json!(1),
            ),
        ] {
            let err = classify(&message).expect_err(&message.to_string());
            assert_eq!(err.id, id, "{message}");
        }
    }

    #[test]
    fn every_access_change_is_marked_destructive() {
        for tool in TOOLS {
            let annotations = &tool.descriptor()["annotations"];
            match tool.access {
                Access::Read => assert_eq!(annotations["readOnlyHint"], true, "{}", tool.name),
                Access::Write => {
                    assert_eq!(annotations["readOnlyHint"], false, "{}", tool.name);
                    assert_eq!(annotations["destructiveHint"], true, "{}", tool.name);
                }
            }
        }
    }

    #[test]
    fn tool_names_are_unique() {
        let mut names = TOOLS.iter().map(|tool| tool.name).collect::<Vec<_>>();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), TOOLS.len());
    }

    #[test]
    fn prompt_names_are_unique() {
        let mut names = PROMPTS.iter().map(|prompt| prompt.name).collect::<Vec<_>>();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), PROMPTS.len());
    }

    fn prompt_arguments(prompt: &Prompt) -> Value {
        let args = prompt
            .arguments
            .iter()
            .map(|arg| (arg.name.to_string(), json!("value")))
            .collect::<serde_json::Map<_, _>>();
        json!({ "name": prompt.name, "arguments": args })
    }

    #[test]
    fn prompts_refuse_a_missing_required_argument() {
        for prompt in PROMPTS {
            for required in prompt.arguments.iter().filter(|arg| arg.required) {
                let mut params = prompt_arguments(prompt);
                params["arguments"][required.name] = json!(" ");
                let err = get_prompt(&params).expect_err("blank required argument");
                assert!(err.contains(required.name), "{}: {err}", prompt.name);
            }
        }
    }

    /// A prompt that names a tool which does not exist sends the model after
    /// something it cannot call.
    #[test]
    fn prompts_only_name_existing_tools() {
        const TOOL_PREFIXES: &[&str] = &[
            "add_",
            "assign_",
            "authorized_",
            "authz_",
            "expiring_",
            "get_",
            "list_",
            "orphan_",
            "remove_",
        ];
        for prompt in PROMPTS {
            let reply = get_prompt(&prompt_arguments(prompt)).expect("prompt renders");
            let text = reply["messages"][0]["content"]["text"]
                .as_str()
                .expect("text content");
            for word in text
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .filter(|word| TOOL_PREFIXES.iter().any(|prefix| word.starts_with(prefix)))
            {
                assert!(
                    TOOLS.iter().any(|tool| tool.name == word),
                    "{} names unknown tool `{word}`",
                    prompt.name
                );
            }
        }
    }

    /// Every advertised argument of a variables-style tool must be a variable
    /// of its document, or the client's value is silently dropped.
    #[test]
    fn input_schema_properties_are_document_variables() {
        for tool in TOOLS {
            let Run::Graphql {
                query,
                wrap_input: false,
                ..
            } = &tool.run
            else {
                continue;
            };
            let schema = (tool.input_schema)();
            for property in schema["properties"].as_object().expect("properties").keys() {
                assert!(
                    query.contains(&format!("${property}:")),
                    "{}: `{property}` is not a variable of its document",
                    tool.name
                );
            }
        }
    }

    /// A minimal value of a JSON Schema's declared shape; for an object, only
    /// its required properties.
    fn sample(schema: &Value) -> Value {
        if let Some(groups) = schema["allOf"].as_array() {
            let mut base = schema.clone();
            base.as_object_mut().unwrap().remove("allOf");
            for group in groups {
                base["required"]
                    .as_array_mut()
                    .unwrap()
                    .push(group["oneOf"][0]["required"][0].clone());
            }
            return sample(&base);
        }
        if let Some(first) = schema["enum"].get(0) {
            return first.clone();
        }
        match schema["type"].as_str() {
            Some("object") => Value::Object(
                schema["required"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|name| {
                        let name = name.as_str().expect("property name");
                        (name.to_string(), sample(&schema["properties"][name]))
                    })
                    .collect(),
            ),
            Some("array") => json!([sample(&schema["items"])]),
            Some("integer") => json!(1),
            _ if schema["format"] == "uuid" => json!("00000000-0000-0000-0000-000000000001"),
            _ => json!("read"),
        }
    }

    /// Pins every tool to what it calls. A GraphQL document whose field or
    /// argument was renamed fails validation (an error without a path) instead
    /// of failing at runtime; with no `AuthContext`, a valid one stops at the
    /// auth gate, which reports an error *with* a path. A request of the app
    /// reads its arguments before it asks anything.
    #[tokio::test]
    async fn tools_fit_what_they_call() {
        let state = test_state();
        let schema = build_schema(state.clone());
        for tool in TOOLS {
            let args = sample(&(tool.input_schema)());
            match &tool.run {
                Run::App(call) => {
                    let mut args = args;
                    if tool.name == "app_write" {
                        args["writes"][0]["values"] = json!({});
                    }
                    // It would wait for a database, which means that it read them.
                    let auth = AuthContext::default();
                    let said = call(&state, &auth, args);
                    let said = tokio::time::timeout(Duration::from_millis(20), said).await;
                    if let Ok(Err(e)) = said {
                        let e = e.to_string();
                        assert!(!e.contains("invalid arguments"), "{}: {e}", tool.name);
                    }
                }
                Run::Graphql {
                    query, wrap_input, ..
                } => {
                    let variables = match wrap_input {
                        true => json!({ "input": args }),
                        false => args,
                    };
                    let request = Request::new(*query).variables(Variables::from_json(variables));
                    let errors = schema.execute(request).await.errors;
                    assert!(
                        !errors.is_empty() && errors.iter().all(|err| !err.path.is_empty()),
                        "{} failed validation: {errors:?}",
                        tool.name
                    );
                }
            }
        }
    }
}
