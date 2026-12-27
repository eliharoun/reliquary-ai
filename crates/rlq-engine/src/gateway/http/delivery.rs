//! The timer covers stalled connections. Check again on the write that
//! releases response bytes, even for a reply ready within a single poll.
use super::Gateway;
use std::{
    io,
    pin::Pin,
    sync::atomic::{AtomicBool, Ordering},
    task::{Context, Poll},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpStream,
};

pub(super) struct Delivery<'a> {
    pub socket: TcpStream,
    pub gateway: &'a Gateway,
    pub protected: &'a AtomicBool,
}

impl AsyncRead for Delivery<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.socket).poll_read(cx, buf)
    }
}

impl AsyncWrite for Delivery<'_> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        if self.protected.load(Ordering::Acquire) && self.gateway.private_key().is_none() {
            return Poll::Ready(Err(io::ErrorKind::ConnectionAborted.into()));
        }
        Pin::new(&mut self.socket).poll_write(cx, bytes)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.socket).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.socket).poll_shutdown(cx)
    }
}

#[cfg(all(test, unix))]
#[test]
#[ignore = "requires disposable loopback sockets"]
fn socket_policy_revocation_before_reply_write() -> Result<(), Box<dyn std::error::Error>> {
    use super::{Body, Denied, Duration, Listener, Reply, timeout};
    use rlq_vault::{fsx::Directory, layout::Vault};
    use std::{fs, io};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let base = std::env::temp_dir().canonicalize()?;
    let nonce = crate::gateway::secret().map_err(|_| io::Error::other("nonce"))?;
    let tmp = base.join(&nonce);
    let root = Directory::absolute(&base)?.mkdir(&nonce)?;
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let home = root.mkdir("home")?;
            let vault = Vault::create(
                &root,
                "vault",
                "test",
                &home.identity_key(true)?,
                b"fixture",
            )?;
            for streamed in [false, true] {
                let mut server = Listener::bind(0, "demo").await?;
                let address = server.gateway.bind_address();
                let file = server
                    .gateway
                    .issue_file(
                        &tmp.join("home"),
                        &tmp.join("vault"),
                        Vault::open(root.child("vault")?)?,
                    )
                    .map_err(|_| io::Error::from(io::ErrorKind::PermissionDenied))?;
                let key = fs::read_to_string(&file)?;
                let input = format!(
                    "GET /v1/models HTTP/1.1\r\nHost: {address}\r\nX-Api-Key: {key}\r\n\r\n"
                );
                let client = async {
                    let mut conn = tokio::net::TcpStream::connect(address).await?;
                    conn.write_all(input.as_bytes()).await?;
                    let mut output = String::new();
                    conn.read_to_string(&mut output).await?;
                    Ok::<_, io::Error>(output)
                };
                let request = server.serve_one(&["/v1/models"], async |_| {
                    if streamed {
                        let path = file.clone();
                        let stream = futures_util::stream::once(async move {
                            fs::remove_file(path)?;
                            Ok::<_, io::Error>("data: confidential\n\n")
                        });
                        Ok(Reply::Events(Body::from_stream(stream)))
                    } else {
                        fs::remove_file(&file).map_err(|_| Denied::Unavailable)?;
                        Ok(Reply::Json(Body::from(r#"{"data":"confidential"}"#)))
                    }
                });
                let (served, received) = timeout(
                    Duration::from_secs(5),
                    futures_util::future::join(request, client),
                )
                .await
                .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?;
                assert!(
                    served.is_ok() || served.is_err_and(|e| e.kind() == io::ErrorKind::InvalidData)
                );
                assert!(!file.exists() && server.gateway.private_key().is_none());
                if received?.contains("confidential") {
                    return Err("delivered after revocation".into());
                }
                vault.unchanged()?;
            }
            Ok::<_, Box<dyn std::error::Error>>(())
        });
    fs::remove_dir_all(tmp)?;
    result
}
