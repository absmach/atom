//! A server on a small app of its own.
#![allow(dead_code)]

use proton_server::{Server, Windows};
use serde_json::Value;
use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;

pub struct Studio {
    pub addr: SocketAddr,
    pub token: String,
    pub dir: PathBuf,
}

/// Serve a small app in a folder of its own.
pub async fn studio(name: &str) -> Studio {
    serving(name, false, None).await
}

pub async fn serving(name: &str, embedded: bool, windows: Option<Arc<dyn Windows>>) -> Studio {
    let dir = std::env::temp_dir().join(format!("proton-server-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("schema")).unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    write("proton.toml", "runtime = \"atom\"\ndatabase = \"sqlite\"\n");
    write(
        "schema/app.cedarschema",
        "@tenant entity Shop { admin: Role };\nentity Tag in [Shop] { shop: Shop, owner: Human, name: String };",
    );
    write(
        "schema/app.cedar",
        "@id(\"read\") permit (principal, action == Action::\"read\", resource is Tag) when { resource.owner == principal };",
    );
    let server = match embedded {
        true => Server::embedded(dir.clone(), 0).await.unwrap(),
        false => Server::within(dir.clone(), 0, windows).await.unwrap(),
    };
    let studio = Studio {
        addr: server.addr(),
        token: server.token().to_string(),
        dir: server.dir().to_path_buf(),
    };
    tokio::spawn(server.run(std::future::pending()));
    studio
}

impl Studio {
    /// Send a request as it is written here, with nothing added to it.
    pub fn raw(&self, line: &str, headers: &[String], body: &str) -> (u16, Value) {
        let mut stream = TcpStream::connect(self.addr).unwrap();
        let mut text = format!("{line} HTTP/1.1\r\nconnection: close\r\n");
        for h in headers {
            text.push_str(&format!("{h}\r\n"));
        }
        text.push_str(&format!(
            "content-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        ));
        stream.write_all(text.as_bytes()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        let status = answer[9..12].parse().unwrap();
        let body = answer.split_once("\r\n\r\n").map_or("", |a| a.1);
        // Chunked, or not.
        let json = body.find(['{', '[', 'n']).map_or("", |i| &body[i..]);
        let mut each = serde_json::Deserializer::from_str(json).into_iter();
        (status, each.next().and_then(Result::ok).unwrap_or_default())
    }

    pub fn own(&self) -> [String; 2] {
        [
            format!("host: {}", self.addr),
            format!("authorization: Bearer {}", self.token),
        ]
    }

    pub async fn ask(&self, line: &str, body: Value) -> (u16, Value) {
        let body = match body.is_null() {
            true => String::new(),
            false => body.to_string(),
        };
        tokio::task::block_in_place(|| self.raw(line, &self.own(), &body))
    }

    pub async fn good(&self, line: &str, body: Value) -> Value {
        let (status, answer) = self.ask(line, body).await;
        assert_eq!(status, 200, "{line}: {answer}");
        answer
    }
}

/// Ask until `wanted` holds of the answer.
pub async fn until(s: &Studio, line: &str, wanted: impl Fn(&Value) -> bool) -> Value {
    let mut now = Value::Null;
    for _ in 0..200 {
        now = s.good(line, Value::Null).await;
        if wanted(&now) {
            return now;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("{line}: {now}");
}
