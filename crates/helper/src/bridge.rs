//! Joins Claude Code to the running session.
//!
//! Claude Code starts its tool servers as child processes. Ours is only a
//! pipe back to the program that already holds the connection, so Claude can
//! be closed and started again without bothering the friend.

use deskside_core::hex;
use rmcp::ServiceExt as _;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, copy};
use tokio::net::{TcpListener, TcpStream};

use crate::tools::Tools;

const TOKEN: usize = 64;

/// Accepts tool connections from this PC that know the token. Returns the
/// text to hand to [`run`] through the environment.
pub async fn listen(tools: Tools) -> std::io::Result<String> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = listener.local_addr()?.port();
    let mut raw = [0u8; TOKEN / 2];
    getrandom::fill(&mut raw).map_err(std::io::Error::other)?;
    let token = hex(&raw);
    let handout = format!("{port}:{token}");
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let (tools, token) = (tools.clone(), token.clone());
            tokio::spawn(async move {
                let mut given = [0u8; TOKEN];
                let read = tokio::time::timeout(std::time::Duration::from_secs(5), stream.read_exact(&mut given)).await;
                let same = given.iter().zip(token.as_bytes()).fold(0, |d, (a, b)| d | (a ^ b)) == 0;
                if !matches!(read, Ok(Ok(_))) || !same {
                    return;
                }
                let _ = stream.set_nodelay(true);
                match tools.serve(stream.into_split()).await {
                    Ok(service) => drop(service.waiting().await),
                    Err(error) => tracing::warn!("tool server: {error}"),
                }
            });
        }
    });
    Ok(handout)
}

/// The child process side: copies bytes both ways until either end closes.
pub async fn run() -> std::io::Result<()> {
    let handout = std::env::var("DESKSIDE_BRIDGE")
        .map_err(|_| std::io::Error::other("this is started by deskside-helper, not by hand"))?;
    let (port, token) = handout
        .split_once(':')
        .ok_or_else(|| std::io::Error::other("bad bridge address"))?;
    let port: u16 = port.parse().map_err(std::io::Error::other)?;
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await?;
    stream.set_nodelay(true)?;
    stream.write_all(token.as_bytes()).await?;
    let (mut from, mut to) = stream.into_split();
    let (mut stdin, mut stdout) = (tokio::io::stdin(), tokio::io::stdout());
    let inward = async {
        let _ = copy(&mut stdin, &mut to).await;
        let _ = to.shutdown().await;
    };
    let outward = async {
        // Flush after every read, or replies would sit in the buffer.
        let mut chunk = vec![0u8; 64 * 1024];
        while let Ok(n @ 1..) = from.read(&mut chunk).await {
            if stdout.write_all(&chunk[..n]).await.is_err() || stdout.flush().await.is_err() {
                break;
            }
        }
    };
    tokio::select! {
        () = inward => {}
        () = outward => {}
    }
    // A pending read on standard input would keep the process alive.
    std::process::exit(0)
}
