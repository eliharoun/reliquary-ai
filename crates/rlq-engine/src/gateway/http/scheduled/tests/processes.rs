//! Inert processes stand in for servers. The test covers process lifetime
//! and HTTP stream leases, without granting access to any model or engine.
use super::*;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use tokio::sync::oneshot;

struct Children {
    live: RefCell<BTreeMap<String, Child>>,
    trace: Rc<RefCell<Vec<String>>>,
    release: RefCell<Option<oneshot::Receiver<()>>>,
}
impl Drop for Children {
    fn drop(&mut self) {
        for child in self.live.get_mut().values_mut() {
            drop(child.stdin.take());
            let _ = child.wait();
        }
    }
}
impl Supervisor for Children {
    async fn start(&self, t: &Target, _: &str) -> Result<(), Denied> {
        assert!(
            self.live.borrow().is_empty(),
            "started before exit confirmation"
        );
        let child = Command::new("/bin/cat")
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| Denied::Unavailable)?;
        self.live.borrow_mut().insert(t.content.clone(), child);
        self.trace.borrow_mut().push(format!("start {}", t.content));
        Ok(())
    }
    async fn stop(&self, name: &str) -> Result<(), Denied> {
        loop {
            {
                let mut live = self.live.borrow_mut();
                let Some(child) = live.get_mut(name) else {
                    return Ok(());
                };
                drop(child.stdin.take());
                if let Some(exit) = child.try_wait().map_err(|_| Denied::Unavailable)? {
                    assert!(exit.success());
                    live.remove(name);
                    self.trace.borrow_mut().push(format!("exit {name}"));
                    return Ok(());
                }
            }
            sleep(Duration::from_millis(5)).await;
        }
    }
    async fn dispatch(&self, t: &Target, call: Dispatch<'_>, _: Lease) -> Result<Reply, Denied> {
        let mut live = self.live.borrow_mut();
        let child = live.get_mut(&t.content).ok_or(Denied::Unavailable)?;
        assert!(child.try_wait().map_err(|_| Denied::Unavailable)?.is_none());
        assert_eq!(call.route, PATH);
        if t.content == "a" {
            let rx = self.release.take().ok_or(Denied::Unavailable)?;
            let stream = stream::once(async { Ok::<_, io::Error>("data: {}\n\n") }).chain(
                stream::once(async move {
                    rx.await.map_err(|_| io::ErrorKind::BrokenPipe)?;
                    Ok("data: [DONE]\n\n")
                }),
            );
            return Ok(Reply::Events(Body::from_stream(stream)));
        }
        Ok(Reply::Json(Body::from("{}")))
    }
}

#[test]
#[ignore = "requires local subprocesses and disposable loopback sockets"]
fn socket_policy_shutdown_after_two_client_switch() -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(async {
        let (tx,rx)=oneshot::channel();
        let trace=Rc::new(RefCell::new(vec![]));
        let supervisor=Children{live:Default::default(),trace:trace.clone(),release:RefCell::new(Some(rx))};
        let mut router=Router::bind(0,vec![target("a",1),target("b",1)],1,2,None,supervisor).await?;
        let key=router.private_key().ok_or(io::ErrorKind::PermissionDenied)?.to_owned();
        let address=router.address();
        let state=router.state.clone();
        let clients=async {
            let mut a=tokio::net::TcpStream::connect(address).await?;
            let body=r#"{"model":"a","prompt":"test","stream":true}"#;
            a.write_all(format!("POST {PATH} HTTP/1.1\r\nHost: {address}\r\nX-Api-Key: {key}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",body.len()).as_bytes()).await?;
            let mut prefix=vec![];
            while !prefix.ends_with(b"data: {}\n\n") {
                assert!(prefix.len()<4096);
                prefix.push(a.read_u8().await?);
            }
            let b=tokio::spawn(client(address,key,"b","test"));
            while !lock(&state).is_ok_and(|s|s.pool.front().is_some_and(|q|q.content=="b")) {
                sleep(Duration::from_millis(10)).await;
            }
            assert_eq!(*trace.borrow(),["start a"]);
            tx.send(()).map_err(|_|io::ErrorKind::BrokenPipe)?;
            let mut rest=String::new();
            a.read_to_string(&mut rest).await?;
            assert!(rest.contains("[DONE]"));
            assert!(b.await??.starts_with("HTTP/1.1 200 "));
            assert_eq!(*trace.borrow(),["start a","exit a","start b"]);
            Ok::<_,io::Error>(())
        };
        let mut outcome=None;
        let cancel=async {outcome=Some(clients.await);};
        timeout(Duration::from_secs(5),router.run_until(cancel,Duration::from_secs(2))).await.map_err(|_|io::ErrorKind::TimedOut)??;
        outcome.ok_or(io::ErrorKind::UnexpectedEof)??;
        assert!(router.private_key().is_none());
        assert!(router.supervisor.live.borrow().is_empty());
        assert_eq!(*trace.borrow(),["start a","exit a","start b","exit b"]);
        Ok(())
    })
}
