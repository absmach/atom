//! Requests to hosts that somebody else names: the code of an app, or an app
//! that introduces itself with an address.
//!
//! Atom stands inside a network whose other services trust it, and beside a
//! cloud's metadata service. So a request goes to public addresses alone,
//! checked where the connection is made, over HTTPS, and follows no redirect.
//! What is on Atom's own network is for who runs Atom to open, by its name.

use std::{
    net::{IpAddr, SocketAddr},
    sync::{Arc, OnceLock},
    time::Duration,
};

use atom_app::functions::{Request, Response};
use atom_app::operations::Fault;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{HeaderName, CONNECTION, CONTENT_LENGTH, HOST, TRANSFER_ENCODING};
use reqwest::{redirect, Client, Method};
use serde_json::{Map, Value};
use url::{Host, Url};

/// The most that is sent, and that is read of an answer.
pub const LARGEST: usize = 8 << 20;
/// What a request may be.
const METHODS: [Method; 6] = [
    Method::GET,
    Method::HEAD,
    Method::POST,
    Method::PUT,
    Method::PATCH,
    Method::DELETE,
];
/// What the connection says, and no code.
const OURS: [HeaderName; 4] = [HOST, CONTENT_LENGTH, TRANSFER_ENCODING, CONNECTION];

/// The requests of an app's code. Connections are kept for the next one.
#[derive(Default)]
pub struct Outbound {
    /// Hosts that may be on this network, and without HTTPS.
    local: Vec<String>,
    public: OnceLock<Client>,
    inside: OnceLock<Client>,
}

impl Outbound {
    pub fn new(local: Vec<String>) -> Self {
        Self {
            local,
            ..Self::default()
        }
    }

    /// Send `request` to one of `hosts`, and no other. It has `time` for all of
    /// it. An answer is one whatever its status.
    pub async fn send(
        &self,
        hosts: &[String],
        request: Request,
        time: Duration,
    ) -> Result<Response, Fault> {
        let refused = |why: String| Fault::Refused(format!("fetch: {why}"));
        let url = Url::parse(&request.url).map_err(|e| refused(format!("{}: {e}", request.url)))?;
        // A query may have a secret in it: only the host is ever said.
        let host = match (url.host_str(), url.port()) {
            (Some(host), Some(port)) => format!("{host}:{port}"),
            (Some(host), None) => host.to_string(),
            (None, _) => return Err(refused("the address has no host".into())),
        };
        if !hosts.contains(&host) {
            return Err(refused(format!(
                "{host} is not among the `hosts` that proton.toml names"
            )));
        }
        let local = self.local.contains(&host);
        let reachable = match url.host() {
            Some(Host::Ipv4(ip)) => is_public(ip.into()),
            Some(Host::Ipv6(ip)) => is_public(ip.into()),
            Some(Host::Domain(_)) | None => true,
        };
        if !local && !(url.scheme() == "https" && reachable) {
            return Err(refused(format!(
                "{host} is reached over HTTPS at a public address. Whoever runs Atom opens \
                 another with ATOM_APP_LOCAL_HOSTS"
            )));
        }
        let method = (METHODS.into_iter()).find(|m| m.as_str() == request.method);
        let method = method.ok_or_else(|| refused(format!("there is no {}", request.method)))?;
        if request.body.len() > LARGEST {
            return Err(refused(format!("it sends at most {LARGEST} bytes")));
        }
        let mut builder = (self.client(local)?)
            .request(method, url)
            .timeout(time)
            .body(request.body);
        for (name, value) in request.headers {
            if OURS.iter().any(|ours| ours.as_str() == name) {
                return Err(refused(format!(
                    "the header `{name}` is not the code's to set"
                )));
            }
            builder = builder.header(name, value);
        }
        let failed = |e: reqwest::Error| match e.is_builder() {
            true => refused("a header has a name or a value that is none".into()),
            false => {
                let why = match e.is_timeout() {
                    true => "did not answer in time",
                    false => "could not be reached, or broke off",
                };
                tracing::warn!(host, error = %e.without_url(), "a request of the app's code failed");
                Fault::Unreachable(format!("{host} {why}"))
            }
        };
        let mut answer = builder.send().await.map_err(failed)?;
        let mut headers = Map::new();
        for (name, value) in answer.headers() {
            let value = String::from_utf8_lossy(value.as_bytes());
            match headers.get_mut(name.as_str()) {
                Some(Value::String(all)) => *all = format!("{all}, {value}"),
                _ => drop(headers.insert(name.to_string(), value.into())),
            }
        }
        let mut body = Vec::new();
        while let Some(chunk) = answer.chunk().await.map_err(failed)? {
            if body.len() + chunk.len() > LARGEST {
                return Err(refused(format!(
                    "{host} answered more than {LARGEST} bytes"
                )));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(Response {
            status: answer.status().as_u16(),
            headers,
            body,
        })
    }

    fn client(&self, local: bool) -> Result<&Client, Fault> {
        let kept = match local {
            true => &self.inside,
            false => &self.public,
        };
        if let Some(client) = kept.get() {
            return Ok(client);
        }
        let made = match local {
            true => plain().build(),
            false => public_only(plain()).build(),
        };
        let made = made.map_err(|e| Fault::Broken(format!("no requests can be made: {e}")))?;
        Ok(kept.get_or_init(|| made))
    }
}

/// A client that goes where it is told: no redirect, and no proxy.
pub fn plain() -> reqwest::ClientBuilder {
    Client::builder()
        .redirect(redirect::Policy::none())
        .no_proxy()
        .user_agent("atom")
}

/// `client`, to public addresses over HTTPS alone. An address that is an IP is
/// not looked up: ask [`is_public`] before.
pub fn public_only(client: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    client.https_only(true).dns_resolver(Arc::new(PublicOnly))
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
pub fn is_public(ip: IpAddr) -> bool {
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
    async fn a_request_goes_to_the_hosts_it_may() {
        let out = Outbound::new(vec!["localhost:1".into(), "127.0.0.1:1".into()]);
        let hosts = [
            "localhost:1",
            "127.0.0.1:1",
            "localhost",
            "127.0.0.1",
            "[::1]",
        ];
        let hosts = hosts.map(String::from);
        let send = |url: &str, name: &str| {
            let request = Request {
                method: "GET".into(),
                url: url.into(),
                headers: vec![(name.into(), "x".into())],
                body: Vec::new(),
            };
            out.send(&hosts, request, Duration::from_secs(5))
        };
        for url in [
            "https://other.example/",
            "https://localhost:1@other.example/",
            "https://localhost:2/",
            "http://localhost/",
            "https://127.0.0.1/",
            "https://[::1]/",
            "file:///etc/passwd",
            "localhost:1",
        ] {
            let e = send(url, "x").await.expect_err(url);
            assert!(matches!(e, Fault::Refused(_)), "{url}: {e:?}");
        }
        // Resolved to this machine, where no public name leads.
        let e = send("https://localhost/", "x").await.expect_err("inside");
        assert!(matches!(e, Fault::Unreachable(_)), "{e:?}");
        // Opened by who runs Atom: nobody listens there.
        for url in ["http://localhost:1/", "http://127.0.0.1:1/?key=1"] {
            let e = send(url, "x").await.expect_err(url);
            assert!(
                matches!(&e, Fault::Unreachable(why) if !why.contains("key")),
                "{e:?}"
            );
        }
        for name in ["host", "content-length", "no name"] {
            let e = send("http://localhost:1/", name).await.expect_err(name);
            assert!(matches!(e, Fault::Refused(_)), "{name}: {e:?}");
        }
    }
}
