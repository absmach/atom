//! `proton serve`: `proton-server <dir> <port>`.

use anyhow::Result;
use std::path::PathBuf;

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let dir = args
        .next()
        .map_or_else(|| PathBuf::from("."), PathBuf::from);
    let port = args.next().and_then(|p| p.to_str()?.parse().ok());
    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let server = proton_server::Server::bind(dir, port.unwrap_or(0)).await?;
        println!("Proton Studio at {}", server.url());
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
