//! Two isolated client launches share a listener, never a bearer token.
//! Only the owner sees the random tokens. The scheduler receives their
//! ordered fingerprints over the authenticated private handoff.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

pub struct TurnKey(Zeroizing<String>);

impl TurnKey {
    pub fn generate() -> Result<Self, Denied> {
        Ok(Self(Zeroizing::new(secret()?)))
    }
    pub fn fingerprint(&self) -> [u8; 32] {
        rlq_vault::records::digest_bytes(self.0.as_bytes())
    }
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

pub(super) struct Turns {
    grants: [(String, [u8; 32]); 2],
    next: AtomicUsize,
}

impl Turns {
    fn authorize(&self, token: &str) -> Result<usize, Denied> {
        let index = self.next.load(Ordering::Acquire);
        let (_, expected) = self.grants.get(index).ok_or(Forbidden)?;
        let supplied = rlq_vault::records::digest_bytes(token.as_bytes());
        if token.len() != 64 || !bool::from(expected.ct_eq(&supplied)) {
            return Err(Forbidden);
        }
        Ok(index)
    }
    pub(super) fn consume(&self, index: usize, model: &str) -> Result<(), Denied> {
        if self.grants.get(index).is_none_or(|(name, _)| name != model) {
            return Err(Forbidden);
        }
        self.next
            .compare_exchange(index, index + 1, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ())
            .map_err(|_| Forbidden)
    }
}

impl Gateway {
    pub(super) fn authenticate(&self, token: &str) -> Result<Option<usize>, Denied> {
        let key = self.key.as_deref().ok_or(Forbidden)?;
        if let Some(turns) = &self.turns {
            return turns.authorize(token).map(Some);
        }
        if !bool::from(key.as_bytes().ct_eq(token.as_bytes())) {
            return Err(Forbidden);
        }
        Ok(None)
    }

    #[cfg(feature = "gateway-http")]
    pub(super) fn limit_pair(&mut self, grants: [(String, [u8; 32]); 2]) -> Result<(), Denied> {
        let [(left, a), (right, b)] = &grants;
        if self.text_client.is_none()
            || self.turns.is_some()
            || self.upstream.len() != 2
            || left == right
            || a == b
            || !self.upstream.contains_key(left)
            || !self.upstream.contains_key(right)
        {
            return Err(Forbidden);
        }
        self.turns = Some(Turns {
            grants,
            next: AtomicUsize::new(0),
        });
        Ok(())
    }
}

#[cfg(all(test, feature = "gateway-http"))]
#[test]
fn keys_are_ordered_bound_and_consumed_once_even_for_parallel_headers() -> Result<(), Denied> {
    let mut g = Gateway::scoped(1234, &["a", "b"])?;
    let [a, b] = [TurnKey::generate()?, TurnKey::generate()?];
    let grants = [("a".into(), a.fingerprint()), ("b".into(), b.fingerprint())];
    assert!(g.limit_pair(grants.clone()).is_err());
    g.text_client = Some(TextClient::ClaudeCode);
    for bad in [
        [("a".into(), a.fingerprint()), ("b".into(), a.fingerprint())],
        [("a".into(), a.fingerprint()), ("a".into(), b.fingerprint())],
        [
            ("a".into(), a.fingerprint()),
            ("other".into(), b.fingerprint()),
        ],
    ] {
        assert!(g.limit_pair(bad).is_err());
    }
    g.limit_pair(grants.clone())?;
    assert!(g.limit_pair(grants).is_err());
    let authorize = |key: &str| {
        g.authorize(
            "POST",
            "/v1/messages?beta=true",
            &[
                ("Host", "localhost:1234"),
                ("Content-Type", "application/json"),
                ("X-Api-Key", key),
            ],
            &["/v1/messages"],
        )
    };
    assert!(authorize(g.private_key().ok_or(Forbidden)?).is_err());
    assert!(authorize(b.as_str()).is_err());
    let body = |model: &str| {
        serde_json::json!({"model":model,"tools":[],"metadata":{"user_id":"fixture"},"max_tokens":16,"stream":true,"system":[{"type":"text","text":"sys"}],"messages":[{"role":"user","content":[{"type":"text","text":"hello"}]}]}).to_string()
    };
    let pending = authorize(a.as_str())?;
    assert!(matches!(
        authorize(a.as_str())?.finish(body("b").as_bytes()),
        Err(Forbidden)
    ));
    authorize(a.as_str())?.finish(body("a").as_bytes())?;
    assert!(pending.finish(body("a").as_bytes()).is_err());
    assert!(authorize(a.as_str()).is_err());
    assert!(authorize(b.as_str())?.finish(body("a").as_bytes()).is_err());
    authorize(b.as_str())?.finish(body("b").as_bytes())?;
    assert!(authorize(b.as_str()).is_err());
    Ok(())
}
