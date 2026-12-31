//! The metadata for a fresh standalone restore or managed copy. The caller
//! owns the held destination handles, private file creation and sync policy.
use super::*;
use crate::inspect::Replica;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Location {
    Root,
    Repair,
}

pub(crate) struct SealBytes {
    pin: Pin,
    record: Vec<u8>,
    signature: Vec<u8>,
}

impl SealBytes {
    fn authenticated(key: &str, pin: &Pin, record: Vec<u8>, signature: Vec<u8>) -> Result<Self> {
        Reference::new(
            pin.vault,
            key,
            &record,
            std::str::from_utf8(&signature).map_err(|_| BAD)?,
            Some(pin),
        )?;
        Ok(Self {
            pin: pin.clone(),
            record,
            signature,
        })
    }

    #[cfg(unix)]
    pub(crate) fn into_parts(self) -> (Vec<u8>, Vec<u8>) {
        (self.record, self.signature)
    }

    /// Validate all inputs before the first callback. The sink must check
    /// authority and write exclusively for each member, including replicas.
    pub(crate) fn emit(
        &self,
        reference: &Reference,
        mut put: impl FnMut(Location, &'static str, &[u8]) -> Result<()>,
    ) -> Result<()> {
        use Location::{Repair, Root};
        ensure(reference.pin() == &self.pin)?;
        let sums = reference.manifest().sums.as_bytes();
        ensure(records::digest(sums) == self.pin.content)?;
        let guide = archive_text()?;
        for (place, name, data) in [
            (Root, "model.json", self.record.as_slice()),
            (Repair, "model.json.copy", self.record.as_slice()),
            (Root, "model.json.sig", self.signature.as_slice()),
            (Repair, "model.json.sig.copy", self.signature.as_slice()),
            (Root, "SHA256SUMS", sums),
            (Root, "README.txt", guide.as_bytes()),
        ] {
            put(place, name, data)?;
        }
        Ok(())
    }
}

impl Proof {
    pub(crate) fn restore_metadata(&self, evidence: &Directory) -> Result<SealBytes> {
        self.recheck_files(evidence)?;
        let seal = seal_bytes(
            evidence,
            &self.key,
            &self.pin,
            [
                Replica::Valid,
                Replica::Valid,
                Replica::Absent,
                Replica::Absent,
            ],
        )?;
        ensure(seal.signature == self.signature)?;
        self.recheck_files(evidence)?;
        Ok(seal)
    }
}

// Select each exact component from a previously diagnosed replica. Never
// fall back on an access failure or on a readable but conflicting member.
pub(crate) fn seal_bytes(
    dir: &Directory,
    key: &str,
    pin: &Pin,
    replicas: [Replica; 4],
) -> Result<SealBytes> {
    ensure(!replicas.contains(&Replica::Altered))?;
    let [primary, sig, copy, sig_copy] = replicas;
    let choose = |a, b, name, backup, max| {
        let path = match (a, b) {
            (Replica::Valid, _) => name,
            (Replica::Absent, Replica::Valid) => backup,
            _ => return Err(BAD),
        };
        limited(dir, path, max)?.ok_or(BAD)
    };
    let record = choose(
        primary,
        copy,
        "model.json",
        "repair/model.json.copy",
        16 << 20,
    )?;
    let signature = choose(
        sig,
        sig_copy,
        "model.json.sig",
        "repair/model.json.sig.copy",
        1024,
    )?;
    SealBytes::authenticated(key, pin, record, signature)
}

pub(crate) fn archive_text() -> Result<String> {
    use fluent::{FluentBundle, FluentResource};
    let mut bundle = FluentBundle::new(vec!["en".parse().map_err(|_| BAD)?]);
    bundle
        .add_resource(
            FluentResource::try_new(include_str!("../../../../locales/en/archive.ftl").to_owned())
                .map_err(|_| BAD)?,
        )
        .map_err(|_| BAD)?;
    let mut errors = vec![];
    let text = bundle.format_pattern(
        bundle
            .get_message("archive")
            .and_then(|m| m.value())
            .ok_or(BAD)?,
        None,
        &mut errors,
    );
    ensure(errors.is_empty())?;
    Ok(text.into_owned())
}

#[test]
fn exact_restore_metadata() -> Result<()> {
    use Location::{Repair, Root};
    let vector: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tests/contracts/recovery-v1.json"))
            .map_err(|_| BAD)?;
    let field = |name: &str| vector.get(name).and_then(|v| v.as_str()).ok_or(BAD);
    let identity = records::parse(field("identity.json")?.as_bytes()).map_err(|_| BAD)?;
    let pin: Pin =
        serde_json::from_value(identity.get("pin").ok_or(BAD)?.clone()).map_err(|_| BAD)?;
    let key = identity
        .get("public_key")
        .and_then(|v| v.as_str())
        .ok_or(BAD)?;
    let record = field("model.json")?.as_bytes();
    let signature = field("model.json.sig")?;
    let reference = Reference::new(pin.vault, key, record, signature, Some(&pin))?;
    let seal = SealBytes::authenticated(key, &pin, record.to_vec(), signature.as_bytes().to_vec())?;
    let expected = [
        (Root, "model.json", record),
        (Repair, "model.json.copy", record),
        (Root, "model.json.sig", signature.as_bytes()),
        (Repair, "model.json.sig.copy", signature.as_bytes()),
        (Root, "SHA256SUMS", field("SHA256SUMS")?.as_bytes()),
        (Root, "README.txt", field("guide")?.as_bytes()),
    ];
    let mut entries = expected.into_iter();
    seal.emit(&reference, |place, name, bytes| {
        assert_eq!(entries.next(), Some((place, name, bytes)));
        Ok(())
    })?;
    assert_eq!(entries.next(), None);

    let full = Failure::io(io::ErrorKind::StorageFull);
    for fail in 1..=expected.len() {
        let mut seen = 0;
        let result = seal.emit(&reference, |_, _, _| {
            seen += 1;
            if seen == fail {
                return Err(full);
            }
            Ok(())
        });
        assert_eq!(seen, fail);
        assert_eq!(result, Err(full));
    }
    let foreign = Reference::new(uuid::Uuid::nil(), key, record, signature, None)?;
    assert_eq!(
        seal.emit(&foreign, |_, _, _| panic!("unexpected output")),
        Err(BAD)
    );
    let mut altered = signature.as_bytes().to_vec();
    *altered.first_mut().ok_or(BAD)? ^= 1;
    assert!(SealBytes::authenticated(key, &pin, record.to_vec(), altered).is_err());
    Ok(())
}
