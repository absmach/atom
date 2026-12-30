//! Atom as an OAuth provider: a person lets another app, or an agent, into
//! their account, with less than all they may do themselves.
//!
//! An app sends the person to [`authorize`], who agrees on the consent page;
//! the app gets a code and exchanges it for [`tokens`]. What it may do is a
//! scoped access token's ([`scopes`]): a credential without a secret, which
//! the tokens name. So every decision narrows them as it does any scoped
//! token, and revoking that credential ends all of them at once.
//!
//! An app is registered by who runs the platform, or describes itself in a
//! [`document`] at its own address, which is its name then ([`clients`]).
//!
//! OAuth 2.1 with PKCE, RFC 8414 and 9728 (metadata), 7009 (revocation),
//! 9207 (`iss`) and 8707 (`resource`), as the authorization part of MCP asks.
//! With the scope `openid` it is OpenID Connect too: the app learns who the
//! person is ([`person`]).
//! Signing in *to* Atom with another provider is `identity`'s, not this.

pub mod authorize;
pub mod clients;
mod document;
pub mod person;
pub mod scopes;
pub mod tokens;

use axum::{
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};

use crate::{config::Config, error::AppError, state::AppState};

/// Why an app does not get what it asked for, as OAuth says it: a code that
/// programs read and a text for whoever wrote the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthError {
    pub code: &'static str,
    pub description: String,
}

impl OAuthError {
    pub fn new(code: &'static str, description: impl Into<String>) -> Self {
        Self {
            code,
            description: description.into(),
        }
    }

    pub(crate) fn request(description: impl Into<String>) -> Self {
        Self::new("invalid_request", description)
    }

    /// The code or refresh token does not work. Never says why: that is for
    /// the history alone.
    pub(crate) fn grant() -> Self {
        Self::new("invalid_grant", "the code or refresh token does not work")
    }

    pub(crate) fn client() -> Self {
        Self::new(
            "invalid_client",
            "no such client, or its secret is not right",
        )
    }
}

impl From<AppError> for OAuthError {
    fn from(error: AppError) -> Self {
        match error {
            AppError::ServiceUnavailable(_) => {
                Self::new("temporarily_unavailable", "try again in a moment")
            }
            error => {
                tracing::error!(%error, "oauth request failed");
                Self::new("server_error", "something went wrong in Atom")
            }
        }
    }
}

impl IntoResponse for OAuthError {
    fn into_response(self) -> Response {
        let status = match self.code {
            "invalid_client" => StatusCode::UNAUTHORIZED,
            "server_error" => StatusCode::INTERNAL_SERVER_ERROR,
            "temporarily_unavailable" => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::BAD_REQUEST,
        };
        let body = json!({ "error": self.code, "error_description": self.description });
        let mut response = (status, Json(body)).into_response();
        let headers = response.headers_mut();
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        if status == StatusCode::UNAUTHORIZED {
            headers.insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Basic"));
        }
        response
    }
}

/// A request's parameters. Each is there once, as OAuth has it, but for
/// `resource`; an empty one is as good as none.
pub(crate) struct Params(Vec<(String, String)>);

impl Params {
    pub fn read(encoded: &str) -> Result<Self, OAuthError> {
        let mut all: Vec<(String, String)> = Vec::new();
        for (name, value) in url::form_urlencoded::parse(encoded.as_bytes()) {
            if value.is_empty() {
                continue;
            }
            if name != "resource" && all.iter().any(|(known, _)| *known == name) {
                return Err(OAuthError::request("a parameter is there twice"));
            }
            all.push((name.into_owned(), value.into_owned()));
        }
        Ok(Self(all))
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        let found = self.0.iter().find(|(known, _)| known == name);
        found.map(|(_, value)| value.as_str())
    }

    /// All of them but `name`, written as a query.
    pub fn without(&self, name: &str) -> String {
        url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(self.0.iter().filter(|(known, _)| known != name))
            .finish()
    }

    pub fn need(&self, name: &str) -> Result<&str, OAuthError> {
        self.get(name)
            .ok_or_else(|| OAuthError::request(format!("{name} is missing")))
    }

    /// Refuses a `resource` that is not Atom's: a token from here is worth
    /// nothing there.
    pub fn check_resources(&self, config: &Config) -> Result<(), OAuthError> {
        let base = issuer(config);
        let ours = |asked: &str| {
            (asked.strip_prefix(base)).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        let mut asked = self.0.iter().filter(|(name, _)| name == "resource");
        match asked.all(|(_, value)| ours(value)) {
            true => Ok(()),
            false => Err(OAuthError::new(
                "invalid_target",
                format!("the resource must be at {base}"),
            )),
        }
    }
}

/// Refuses everything while the provider is off.
pub fn enabled(state: &AppState) -> Result<(), AppError> {
    match state.config.oauth_provider.enabled {
        true => Ok(()),
        false => Err(AppError::not_found(
            "the OAuth provider is off: ATOM_OAUTH_PROVIDER_ENABLED=true turns it on",
        )),
    }
}

/// Atom's address, which is its name as an issuer too.
pub fn issuer(config: &Config) -> &str {
    config.public_base_url.trim_end_matches('/')
}

/// How apps may prove who they are at the token endpoint.
const CLIENT_AUTH: [&str; 3] = ["none", "client_secret_basic", "client_secret_post"];

/// `/.well-known/oauth-authorization-server` (RFC 8414), and the same as
/// `/.well-known/openid-configuration` (OpenID Connect Discovery).
pub fn metadata(config: &Config) -> Value {
    let base = issuer(config);
    json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/oauth/authorize"),
        "token_endpoint": format!("{base}/oauth/token"),
        "revocation_endpoint": format!("{base}/oauth/revoke"),
        "jwks_uri": format!("{base}/.well-known/jwks.json"),
        "userinfo_endpoint": format!("{base}/oauth/userinfo"),
        "scopes_supported": scopes::NAMED,
        "claims_supported": person::CLAIMS,
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["ES256"],
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": CLIENT_AUTH,
        "revocation_endpoint_auth_methods_supported": CLIENT_AUTH,
        "authorization_response_iss_parameter_supported": true,
        "client_id_metadata_document_supported": config.oauth_provider.client_hosts.any(),
    })
}

/// `/.well-known/oauth-protected-resource` (RFC 9728): where to ask for access
/// to what Atom serves at `path`. The names of the app's models are not in it:
/// anybody may read it.
pub fn resource_metadata(config: &Config, path: &str) -> Value {
    let base = issuer(config);
    json!({
        "resource": format!("{base}{path}"),
        "authorization_servers": [base],
        "scopes_supported": [scopes::READ, scopes::WRITE],
        "bearer_methods_supported": ["header"],
        "resource_name": "Atom",
    })
}

/// What a refusal at `path` says in `WWW-Authenticate`, so that a client finds
/// its way to the consent page by itself.
pub fn challenge(config: &Config, path: &str) -> String {
    if !config.oauth_provider.enabled {
        return "Bearer".to_string();
    }
    format!(
        r#"Bearer resource_metadata="{}/.well-known/oauth-protected-resource{path}""#,
        issuer(config)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_parameter_is_there_once() {
        let params = Params::read("client_id=a&state=&state=x%20y&resource=b&resource=c").unwrap();
        assert_eq!(params.get("client_id"), Some("a"));
        assert_eq!(params.get("state"), Some("x y"));
        assert_eq!(params.need("scope").unwrap_err().code, "invalid_request");
        assert!(Params::read("client_id=a&client_id=b").is_err());
    }

    #[test]
    fn a_resource_is_atoms_own() {
        let mut config = Config::for_tests();
        config.public_base_url = "https://atom.example.com/".into();
        let check = |query: &str| Params::read(query).unwrap().check_resources(&config);
        for ours in [
            "",
            "https://atom.example.com",
            "https://atom.example.com/mcp",
        ] {
            assert!(check(&format!("resource={ours}")).is_ok(), "{ours}");
        }
        for other in [
            "https://atom.example.com.evil.com/mcp",
            "https://other.com/mcp",
        ] {
            let refused = check(&format!("resource={other}")).unwrap_err();
            assert_eq!(refused.code, "invalid_target");
        }
    }

    #[test]
    fn metadata_is_what_an_mcp_client_looks_for() {
        let mut config = Config::for_tests();
        config.public_base_url = "https://atom.example.com/".into();
        assert_eq!(challenge(&config, "/mcp"), "Bearer");
        config.oauth_provider.enabled = true;
        assert_eq!(
            challenge(&config, "/mcp"),
            "Bearer resource_metadata=\"https://atom.example.com/.well-known/oauth-protected-resource/mcp\""
        );
        let all = metadata(&config);
        assert_eq!(all["issuer"], "https://atom.example.com");
        assert_eq!(all["client_id_metadata_document_supported"], true);
        assert!(all["token_endpoint_auth_methods_supported"]
            .as_array()
            .is_some_and(|methods| methods.contains(&json!("none"))));
        assert_eq!(all["code_challenge_methods_supported"], json!(["S256"]));
        let resource = resource_metadata(&config, "/mcp");
        assert_eq!(resource["resource"], "https://atom.example.com/mcp");
        assert_eq!(resource["authorization_servers"], json!([all["issuer"]]));
    }
}
