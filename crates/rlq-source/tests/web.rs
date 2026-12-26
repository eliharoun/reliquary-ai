use rlq_source::{Error, Response, web::*};
use std::time::{Duration, UNIX_EPOCH};

#[test]
fn gates_win_over_all_other_observations() {
    for status in [200, 401, 403, 404, 407, 410, 416, 429, 451, 500, 503] {
        let mut attempt = Attempts::default();
        assert_eq!(
            attempt.decide(status, true, true, None, 0),
            Decision::Denied
        );
        assert_eq!(attempt.decide(404, false, false, None, 0), Decision::Denied);
    }
    let mut proxy = Attempts::default();
    assert_eq!(proxy.decide(407, false, true, None, 0), Decision::Denied);
    assert_eq!(proxy.decide(410, false, false, None, 0), Decision::Denied);
    let mut attempt = Attempts::default();
    assert_eq!(
        attempt.decide(403, false, true, None, 0),
        Decision::RefreshPinned
    );
    assert_eq!(attempt.decide(403, false, true, None, 0), Decision::Denied);
    let mut attempt = Attempts::default();
    assert_eq!(
        attempt.decide(429, false, false, Some(180), 0),
        Decision::WaitMillis(180000)
    );
    assert_eq!(retry_after("120", UNIX_EPOCH), Some(120));
    assert_eq!(
        retry_after(
            "Thu, 01 Jan 1970 00:02:00 GMT",
            UNIX_EPOCH + Duration::from_secs(20)
        ),
        Some(100)
    );
    for _ in 0..8 {
        assert!(matches!(
            attempt.decide(503, false, false, None, 0),
            Decision::WaitMillis(_)
        ))
    }
    assert_eq!(attempt.decide(503, false, false, None, 0), Decision::Pause);
    attempt.progress();
    assert_eq!(
        attempt.decide(404, false, false, None, 0),
        Decision::OfferOnly
    );
    assert_eq!(alternative(None, None, false), Err(Error::Replan));
    assert_eq!(alternative(None, None, true), Ok(false));
    let hash = "f".repeat(64);
    assert_eq!(alternative(Some(&hash), Some(&hash), true), Ok(true));
    assert_eq!(
        alternative(Some(&hash), Some(&"a".repeat(64)), true),
        Err(Error::Mismatch)
    );
}

#[test]
fn restart_is_fresh_and_bounded() -> Result<(), Error> {
    let data = b"hello";
    let response = |body: &'static [u8]| Response {
        status: 200,
        encoding: None,
        restriction: false,
        range: None,
        body: Box::new(body),
    };
    let spec = Direct::new("file.bin", 5, 5, Some(rlq_vault::records::digest(data)))?;
    let mut first = vec![];
    assert_eq!(
        spec.receive(response(b"he"), |_, block| {
            first.extend_from_slice(block);
            Ok(())
        }),
        Err(Error::Interrupted)
    );
    let mut second = vec![];
    spec.receive(response(data), |at, block| {
        assert_eq!(at, 0);
        second.extend_from_slice(block);
        Ok(())
    })?;
    assert_eq!(second, data);
    assert_eq!(
        spec.receive(response(b"other"), |_, _| Ok(())),
        Err(Error::Mismatch)
    );
    assert_eq!(
        spec.receive(response(b"hello!"), |_, _| Ok(())),
        Err(Error::Invalid)
    );
    assert!(Direct::new("../x", 1, 5, None).is_err());
    assert!(Direct::new("x", 6, 5, None).is_err());
    Ok(())
}

#[test]
fn server_throttles_cannot_wrap_or_be_shortened() {
    let now = UNIX_EPOCH + Duration::from_millis(50_750);
    for raw in [
        "18446744073709551616",
        "18446744073709551615",
        "18446744073709552",
        &"9".repeat(4096),
    ] {
        let delay = retry_after(raw, now);
        for status in [0, 408, 429, 503] {
            assert_eq!(
                Attempts::default().decide(status, false, false, delay, 123),
                Decision::Pause
            );
        }
        assert_eq!(
            Attempts::default().decide(429, true, false, delay, 123),
            Decision::Denied
        );
    }
    assert_eq!(retry_after("", now), None);
    assert_eq!(
        retry_after(&format!("{}120", "0".repeat(128)), now),
        Some(120)
    );
    assert_eq!(retry_after("Thu, 01 Jan 1970 00:02:00 GMT", now), Some(70));
    assert_eq!(retry_after("Thu, 01 Jan 1970 00:00:00 GMT", now), Some(0));
    let mut attempts = Attempts::default();
    for delay in [1, 2, 4, 8, 16, 32, 60, 60, 60] {
        assert_eq!(
            attempts.decide(429, false, false, None, 999),
            Decision::WaitMillis(delay * 1000 + 999)
        );
    }
    assert_eq!(
        attempts.decide(429, false, false, Some(120), 999),
        Decision::Pause
    );
    attempts.progress();
    assert_eq!(
        attempts.decide(429, false, false, Some(120), 999),
        Decision::WaitMillis(120000)
    );
}
