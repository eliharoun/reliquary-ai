//! Host-private attestations for deterministic recovery artifacts. The scope
//! comes from independently verified inputs, never the receipt itself.
use super::*;
use base64::prelude::*;
use ed25519_dalek::{Signature, Signer};

fn statement(scope: &str, sums: &str, index: &[u8; 32], recovery: &[u8; 32]) -> Result<Vec<u8>> {
    ensure(
        scope.len() == 64
            && scope
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
    )?;
    Ok([
        b"Reliquary-ai local runtime recovery v1\n".as_slice(),
        scope.as_bytes(),
        &Sha256::digest(sums.as_bytes()),
        index,
        recovery,
    ]
    .concat())
}
impl AssetProof {
    /// Sign only an encoder result or an authenticated recovery statement.
    pub fn receipt(&self, scope: &str, identity: &records::Identity) -> Result<String> {
        let index = &self.seal.index_hash;
        let recovery = &self.seal.recovery_hash;
        let signature = identity
            .0
            .sign(&statement(scope, &self.sums, index, recovery)?);
        Ok(BASE64_STANDARD.encode([index.as_slice(), recovery, &signature.to_bytes()].concat()))
    }
}
impl Assets {
    pub fn authenticate_receipt(
        &self,
        scope: &str,
        receipt: &str,
        local_key: &str,
    ) -> Result<AssetProof> {
        ensure(receipt.len() == 172)?;
        let raw = BASE64_STANDARD.decode(receipt).map_err(|_| BAD)?;
        let index_hash = raw.get(..32).ok_or(BAD)?.try_into().map_err(|_| BAD)?;
        let recovery_hash = raw.get(32..64).ok_or(BAD)?.try_into().map_err(|_| BAD)?;
        let signature = Signature::from_slice(raw.get(64..).ok_or(BAD)?).map_err(|_| BAD)?;
        records::public(local_key)
            .map_err(|_| BAD)?
            .verify_strict(
                &statement(scope, &self.sums, &index_hash, &recovery_hash)?,
                &signature,
            )
            .map_err(|_| BAD)?;
        Ok(AssetProof {
            sums: self.sums.clone(),
            seal: Seal {
                layout: self.layout,
                index_hash,
                recovery_hash,
            },
        })
    }
}
