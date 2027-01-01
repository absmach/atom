//! What the app's functions cost while another service makes them wait.

use std::time::{Duration, Instant};

use axum::{extract::Path, routing::post, Router};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::{
    jobs::beside,
    world::{Ask, World},
    Client,
};

/// The other service: it answers after as many milliseconds as its path says.
/// `proton.toml` names it.
pub const HOST: &str = "localhost:47811";

pub async fn serve() -> std::io::Result<()> {
    let answer = |Path(ms): Path<u64>| async move {
        tokio::time::sleep(Duration::from_millis(ms)).await;
        "heard"
    };
    let app = Router::new().route("/:ms", post(answer));
    let listener = tokio::net::TcpListener::bind(HOST).await?;
    tokio::spawn(async move { axum::serve(listener, app).await });
    Ok(())
}

/// A call of the function on the `n`th note, whose service waits for `wait` ms.
fn send(world: &World, n: usize, wait: u64) -> Value {
    json!({ "operation": "Note.send", "tenant_id": world.tenant, "id": world.notes[n % world.notes.len()],
        "input": { "title": format!("sent {n}"), "wait": wait } })
}

/// The function as a client asks for it, of a service that answers at once.
pub fn ask() -> Ask {
    Ask {
        name: "function: asks, and writes",
        admin: false,
        path: "/app/execute",
        body: Box::new(|world, n| send(world, n, 0)),
        status: 200,
    }
}

/// Megabytes of memory this process holds now, its program not counted.
fn memory() -> f64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|l| l.strip_prefix("RssAnon:"));
    let kb = line.and_then(|l| l.trim().strip_suffix(" kB")?.parse::<f64>().ok());
    (kb.unwrap_or(0.0) / 1e3).round()
}

fn threads() -> usize {
    std::fs::read_dir("/proc/self/task").map_or(0, |all| all.count())
}

/// As many functions as run at once wait for a slow service, for a few
/// seconds, while `client` changes `record` as `admin`.
pub async fn measure(
    world: &World,
    client: &Client,
    member: &str,
    admin: &str,
    record: Value,
) -> anyhow::Result<Value> {
    const AT_ONCE: usize = 64;
    let mut writes = Vec::new();
    let mut memories = vec![memory()];
    let mut running = vec![threads()];
    let mut rate = 0.0;
    // First alone, for two seconds.
    for run in [false, true] {
        let stop = CancellationToken::new();
        let (own, token, record) = (client.clone(), admin.to_string(), record.clone());
        let person = tokio::spawn(beside(own, token, record, stop.clone()));
        if run {
            let began = Instant::now();
            let mut all = tokio::task::JoinSet::new();
            for n in 0..AT_ONCE * 4 {
                if n >= AT_ONCE {
                    all.join_next().await.expect("one of them")?;
                }
                let (client, token) = (client.clone(), member.to_string());
                let body = send(world, n, 1000);
                all.spawn(async move {
                    let (status, says) =
                        (client.post("/app/execute", &token, &body).await).expect("an answer");
                    assert_eq!(status, 200, "{says}");
                });
            }
            // All of them wait by now.
            tokio::time::sleep(Duration::from_millis(500)).await;
            memories.push(memory());
            running.push(threads());
            while let Some(done) = all.join_next().await {
                done?;
            }
            rate = (AT_ONCE * 4) as f64 / began.elapsed().as_secs_f64();
        } else {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        stop.cancel();
        writes.push(person.await?);
    }
    Ok(json!({
        "at_once": AT_ONCE, "service_ms": 1000, "per_second": rate,
        "memory_mb_before_and_during": memories, "threads_before_and_during": running,
        "write_p50_p95_ms": writes[0], "write_beside_functions_p50_p95_ms": writes[1],
    }))
}
