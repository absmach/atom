//! An app that nobody registered describes itself: its `client_id` is the
//! address of a JSON document with its name and where it takes people back to
//! (OAuth Client ID Metadata Document). Whoever holds the address holds the
//! name, so the consent page shows the host.
//!
//! The address comes from whoever sends a person here, so fetching it must not
//! let them reach what only Atom can: public addresses alone, checked where
//! the connection is made, over HTTPS, with no redirect, no proxy, a short
//! time and a small size. Only a signed-in person's request fetches one.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};

use atom_platform::outbound;
use serde::Deserialize;
use url::{Host, Url};

use super::clients::{app_name, check_redirect, MOST_REDIRECTS};
use crate::config::OAuthProviderConfig;

/// The largest document, in bytes.
const LARGEST: usize = 64 * 1024;
/// How long all of a fetch may take.
const PATIENCE: Duration = Duration::from_secs(5);
/// How long a document is kept, and how many are.
const FRESH: Duration = Duration::from_secs(600);
const KEPT: usize = 256;

/// What an app says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Document {
    pub name: String,
    pub redirect_uris: Vec<String>,
}

static READ: LazyLock<Mutex<HashMap<String, (Instant, Document)>>> = LazyLock::new(Mutex::default);

/// Whether `client_id` is an address, not the id of a registered app.
pub(crate) fn is_address(client_id: &str) -> bool {
    client_id.contains("://")
}

/// The document `client_id` leads to; why not, otherwise.
pub(crate) async fn read(cfg: &OAuthProviderConfig, client_id: &str) -> Result<Document, String> {
    let address = address(cfg, client_id)?;
    let known = {
        let read = READ.lock().unwrap_or_else(PoisonError::into_inner);
        (read.get(client_id))
            .filter(|(at, _)| at.elapsed() < FRESH)
            .map(|(_, document)| document.clone())
    };
    if let Some(document) = known {
        return Ok(document);
    }
    let bytes = fetch(cfg, address.clone()).await.map_err(|error| {
        tracing::warn!(client_id, %error, "oauth client document not read");
        "the app's description could not be read from its address".to_string()
    })?;
    let document = parse(client_id, &address, &bytes)?;
    let mut read = READ.lock().unwrap_or_else(PoisonError::into_inner);
    if read.len() >= KEPT {
        read.retain(|_, (at, _)| at.elapsed() < FRESH);
        if read.len() >= KEPT {
            read.clear();
        }
    }
    read.insert(client_id.to_string(), (Instant::now(), document.clone()));
    Ok(document)
}

/// `client_id` as an address Atom may fetch, on a host it accepts.
pub(crate) fn address(cfg: &OAuthProviderConfig, client_id: &str) -> Result<Url, String> {
    let bad = || "the client_id is not an address that describes an app".to_string();
    let url = Url::parse(client_id).map_err(|_| bad())?;
    // Written as it is fetched: no `..`, no default port, no capitals, or two
    // spellings would be two apps with one description.
    if url.as_str() != client_id
        || client_id.len() > 500
        || url.path() == "/"
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(bad());
    }
    if !cfg.insecure_documents {
        // A bare IP address is nobody's name.
        if url.scheme() != "https" || !matches!(url.host(), Some(Host::Domain(_))) {
            return Err(bad());
        }
    }
    let host = url.host_str().ok_or_else(bad)?;
    if !cfg.client_hosts.accepts(host) {
        return Err(format!("apps from {host} are not accepted here"));
    }
    Ok(url)
}

async fn fetch(cfg: &OAuthProviderConfig, address: Url) -> anyhow::Result<Vec<u8>> {
    let mut client = outbound::plain().timeout(PATIENCE);
    if !cfg.insecure_documents {
        client = outbound::public_only(client);
    }
    let mut response = client
        .build()?
        .get(address)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await?;
    anyhow::ensure!(
        response.status() == reqwest::StatusCode::OK,
        "answered {}",
        response.status()
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        anyhow::ensure!(
            bytes.len() + chunk.len() <= LARGEST,
            "larger than {LARGEST}"
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn parse(client_id: &str, address: &Url, bytes: &[u8]) -> Result<Document, String> {
    #[derive(Deserialize)]
    struct Said {
        client_id: String,
        client_name: Option<String>,
        redirect_uris: Vec<String>,
        token_endpoint_auth_method: Option<String>,
    }
    let said: Said = serde_json::from_slice(bytes)
        .map_err(|_| "the app's description is not one Atom can read".to_string())?;
    if said.client_id != client_id {
        return Err("the app's description is of another app".into());
    }
    if (said.token_endpoint_auth_method.as_deref()).is_some_and(|method| method != "none") {
        return Err("the app must use token_endpoint_auth_method none".into());
    }
    if said.redirect_uris.is_empty() || said.redirect_uris.len() > MOST_REDIRECTS {
        return Err(format!(
            "the app's description needs 1 to {MOST_REDIRECTS} redirect_uris"
        ));
    }
    for uri in &said.redirect_uris {
        check_redirect(uri)?;
    }
    let host = address.host_str().unwrap_or_default();
    Ok(Document {
        name: app_name(said.client_name.as_deref().unwrap_or(host))
            .unwrap_or_else(|_| host.to_string()),
        redirect_uris: said.redirect_uris,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ClientHosts;

    fn cfg() -> OAuthProviderConfig {
        OAuthProviderConfig::default_with("https://atom.example.com")
    }

    #[tokio::test]
    async fn a_name_of_this_machine_resolves_to_nothing() {
        let refused = fetch(&cfg(), "https://localhost/app.json".parse().unwrap()).await;
        assert!(refused.is_err());
    }

    #[test]
    fn an_app_is_named_by_a_plain_https_address() {
        let ok = "https://app.example.com/client.json";
        assert!(address(&cfg(), ok).is_ok());
        for bad in [
            "http://app.example.com/client.json",
            "https://app.example.com/",
            "https://app.example.com",
            "https://APP.example.com/client.json",
            "https://app.example.com:443/client.json",
            "https://app.example.com/a/../client.json",
            "https://app.example.com/client.json#me",
            "https://user@app.example.com/client.json",
            "https://127.0.0.1/client.json",
            "https://2130706433/client.json",
            "https://[::1]/client.json",
            "file:///etc/passwd",
            "://",
        ] {
            assert!(address(&cfg(), bad).is_err(), "{bad}");
        }
        let mut some = cfg();
        some.client_hosts = ClientHosts::Only(vec!["claude.ai".into()]);
        assert!(address(&some, "https://claude.ai/client.json").is_ok());
        assert!(address(&some, ok).is_err());
        assert!(address(&some, "https://claude.ai.example.com/client.json").is_err());
    }

    #[test]
    fn a_description_is_of_the_app_at_its_address() {
        let id = "https://app.example.com/client.json";
        let read =
            |body: serde_json::Value| parse(id, &id.parse().unwrap(), body.to_string().as_bytes());
        let back = ["https://app.example.com/callback"];
        let document = read(serde_json::json!({
            "client_id": id, "client_name": " An\u{202e} App\n", "redirect_uris": back,
            "token_endpoint_auth_method": "none", "logo_uri": "https://app.example.com/logo.png",
        }))
        .unwrap();
        assert_eq!(document.name, "An App", "nothing that hides the rest");
        assert_eq!(document.redirect_uris, back);
        let unnamed = serde_json::json!({ "client_id": id, "redirect_uris": back });
        assert_eq!(read(unnamed).unwrap().name, "app.example.com");
        for bad in [
            serde_json::json!({ "client_id": "https://bank.example.com/a", "redirect_uris": back }),
            serde_json::json!({ "client_id": id, "redirect_uris": [] }),
            serde_json::json!({ "client_id": id, "redirect_uris": ["javascript:alert(1)"] }),
            serde_json::json!({ "client_id": id }),
            serde_json::json!({ "client_id": id, "redirect_uris": back,
                "token_endpoint_auth_method": "client_secret_basic" }),
        ] {
            assert!(read(bad.clone()).is_err(), "{bad}");
        }
    }
}
