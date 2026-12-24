//! `proton serve`: `proton-server <dir> <port>`, or with `--embedded` after
//! them for a program that shows Studio in a page of its own.

use anyhow::Result;
use std::path::PathBuf;

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let dir = args
        .next()
        .map_or_else(|| PathBuf::from("."), PathBuf::from);
    let port = args.next().and_then(|p| p.to_str()?.parse().ok());
    let embedded = args.next().is_some_and(|a| a == "--embedded");
    let runtime = proton_server::runtime()?;
    runtime.block_on(async {
        let port = port.unwrap_or(0);
        let server = match embedded {
            true => proton_server::Server::embedded(dir, port).await?,
            false => proton_server::Server::bind(dir, port).await?,
        };
        println!("Atom Studio at {}", server.url());
        server.run(stopped()).await
    })
}

async fn stopped() {
    let ended = async {
        #[cfg(unix)]
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
            return;
        }
        std::future::pending::<()>().await
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = ended => {}
    }
}
