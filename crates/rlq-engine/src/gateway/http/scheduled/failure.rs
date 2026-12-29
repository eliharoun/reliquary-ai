use super::*;
use axum::body::Bytes;

#[test]
fn broken_response_retires_only_after_the_final_lease() -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            for events in [false, true] {
                let mut pool = Pool::new(1, 2);
                let request = |id| Request {
                    id,
                    content: "a".into(),
                    runtime: "cpu".into(),
                    context: 512,
                    bytes: 1,
                    parallelism: 2,
                };
                let now = Instant::now();
                assert_eq!(pool.submit(request(1), now), Decision::Start);
                assert!(pool.ready("a", 1));
                let state = Arc::new(Mutex::new(State { next: 1, pool }));
                let lease = Lease(Arc::new(Ticket {
                    id: 1,
                    state: state.clone(),
                }));
                let delivery = lease.clone();
                let body = Body::from_stream(stream::iter([
                    Err(io::Error::from(io::ErrorKind::BrokenPipe)),
                    Ok(Bytes::from_static(b"unexpected")),
                ]));
                let mut frames =
                    held(body, lease, events, Duration::from_secs(10)).into_data_stream();
                assert!(matches!(frames.next().await, Some(Err(_))));
                assert!(frames.next().await.is_none());
                let pool = || state.lock().map_err(|_| io::ErrorKind::Other);
                assert_eq!(pool()?.pool.submit(request(2), now), Decision::Queued);
                drop(delivery);
                assert_eq!(pool()?.pool.advance(now), Decision::Stop("a".into()));
            }
            Ok(())
        })
}
