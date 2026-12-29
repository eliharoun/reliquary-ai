use super::health_status;
use crate::health::Reason;
use axum::body::Body;
use futures_util::stream;
use hyper::Response;
use std::io;
use tokio::runtime::Builder;

const READY: &str = r#"{"status":"ok"}"#;
const LOADING: &str =
    r#"{"error":{"code":503,"message":"Loading model","type":"unavailable_error"}}"#;
const JSON: &str = "application/json";

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn reply(status: u16, body: Body) -> Result<Response<Body>, axum::http::Error> {
    Response::builder()
        .status(status)
        .header("content-type", JSON)
        .body(body)
}

#[test]
fn health_status_binds_the_http_status_to_one_exact_document() -> TestResult {
    Builder::new_current_thread().build()?.block_on(async {
        for (status, body) in [(200, READY), (503, LOADING)] {
            for media in [JSON, "application/json; charset=utf-8"] {
                let response = Response::builder()
                    .status(status)
                    .header("content-type", media)
                    .body(Body::from(body))?;
                assert_eq!(health_status(response).await, Ok(status));
            }
        }
        for (status, body) in [
            (200, LOADING),
            (503, READY),
            (201, READY),
            (500, LOADING),
            (200, ""),
            (200, r#"{"status":"ok""#),
            (200, r#"{"status":"ok"}{}"#),
            (200, r#"{"status":"OK"}"#),
            (200, r#"{"status":"ok","error":null}"#),
            (200, r#"{"status":"ok","status":"ok"}"#),
            (200, r#"{"status":"loading","stat\u0075s":"ok"}"#),
            (200, r#"["ok"]"#),
            (503, r#"{"error":"Loading model"}"#),
            (503, r#"{"error":{"code":503,"message":"Loading model"}}"#),
            (503, r#"{"error":{"code":500,"message":"Loading model","type":"unavailable_error"}}"#),
            (503, r#"{"error":{"code":503,"message":"Busy","type":"unavailable_error"}}"#),
            (503, r#"{"error":{"code":503,"message":"Loading model","type":"other"}}"#),
            (503, r#"{"error":{"code":503,"code":503,"message":"Loading model","type":"unavailable_error"}}"#),
            (503, r#"{"error":{"code":503,"message":"Loading model","type":"unavailable_error","extra":0}}"#),
        ] {
            assert_eq!(
                health_status(reply(status, Body::from(body))?).await,
                Err(Reason::Protocol),
                "{status} {body}"
            );
        }
        Ok(())
    })
}

#[test]
fn health_status_requires_one_json_media_type_and_no_encoding() -> TestResult {
    Builder::new_current_thread().build()?.block_on(async {
        for headers in [
            Response::builder(),
            Response::builder().header("content-type", "text/plain"),
            Response::builder().header("content-type", "application/jsonp"),
            Response::builder().header("content-type", "application/json; charset=latin1"),
            Response::builder().header(
                "content-type",
                "application/json; charset=utf-8; charset=utf-8",
            ),
            Response::builder()
                .header("content-type", JSON)
                .header("content-type", JSON),
            Response::builder()
                .header("content-type", JSON)
                .header("content-encoding", "gzip"),
            Response::builder()
                .header("content-type", JSON)
                .header("content-encoding", "identity"),
        ] {
            let response = headers.body(Body::from(READY))?;
            assert_eq!(health_status(response).await, Err(Reason::Protocol));
        }
        Ok(())
    })
}

#[test]
fn health_status_bounds_the_whole_stream_and_checks_its_end() -> TestResult {
    Builder::new_current_thread().build()?.block_on(async {
        for (size, expected) in [(16384, Ok(200)), (16385, Err(Reason::Protocol))] {
            let body = Body::from_stream(stream::iter([
                Ok::<_, io::Error>(READY.to_owned()),
                Ok(" ".repeat(size - READY.len())),
            ]));
            assert_eq!(health_status(reply(200, body)?).await, expected);
        }
        let truncated = Body::from_stream(stream::iter([
            Ok(READY),
            Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
        ]));
        for body in [truncated, Body::from(vec![0xff])] {
            assert_eq!(
                health_status(reply(200, body)?).await,
                Err(Reason::Protocol)
            );
        }
        Ok(())
    })
}
