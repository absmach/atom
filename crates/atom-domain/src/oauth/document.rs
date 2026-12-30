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
    net::{IpAddr, SocketAddr},
    sync::{Arc, LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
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
    let mut client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(PATIENCE)
        .no_proxy()
        .user_agent("atom");
    if !cfg.insecure_documents {
        client = client.https_only(true).dns_resolver(Arc::new(PublicOnly));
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

/// Resolves names to public addresses alone. The connection goes to one of
/// what this returns, so a name that changes its mind in between gains nothing.
struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let public: Vec<SocketAddr> = found.filter(|a| is_public(a.ip())).collect();
            if public.is_empty() {
                return Err(format!("{} has no public address", name.as_str()).into());
            }
            Ok(Box::new(public.into_iter()) as Addrs)
        })
    }
}

/// Whether anybody on the Internet could reach `ip`: not this machine, its
/// network, a cloud's metadata service, or an address with one of those in it.
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && (64..128).contains(&b))
                || (a == 192 && b == 0 && c == 0)
                || (a == 192 && b == 88 && c == 99)
                || (a == 198 && (18..20).contains(&b)))
        }
        IpAddr::V6(ip) => {
            let [a, b, ..] = ip.segments();
            // Global unicast, but for what tunnels to IPv4 (2001::/23 with
            // Teredo, 2002::/16) and documentation.
            (a & 0xe000) == 0x2000
                && !(a == 0x2001 && b < 0x200)
                && !(a == 0x2001 && b == 0xdb8)
                && a != 0x2002
                && a != 0x3fff
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ClientHosts;

    fn cfg() -> OAuthProviderConfig {
        OAuthProviderConfig::default_with("https://atom.example.com")
    }

    #[test]
    fn only_public_addresses_are_reached() {
        for ip in ["1.1.1.1", "93.184.216.34", "2606:4700::1111", "100.63.0.1"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "127.0.0.1",
            "0.0.0.0",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "192.0.0.1",
            "198.18.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "::",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "64:ff9b::a00:1",
            "fe80::1",
            "fd00:ec2::254",
            "ff02::1",
            "2002:7f00:1::",
            "2001:0:7f00:1::",
            "2001:db8::1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[tokio::test]
    async fn a_name_of_this_machine_resolves_to_nothing() {
        let resolved = PublicOnly.resolve("localhost".parse().unwrap()).await;
        assert!(resolved.is_err());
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
