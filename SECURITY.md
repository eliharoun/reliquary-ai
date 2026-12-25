# Security reports

This development build has no supported release. Report faults privately to
the repository owner. Include the commit, platform and a minimal synthetic
fixture. Keep credentials, account details, paths and model data out of
reports. A public reporting channel has yet to be designated.

Use disposable test folders only. The Unix commands can change vault contents
after approval. Keep each destination exclusively controlled and private.
Use separate, physical paths without links. Keep copies outside the vault,
including independently protected evidence and a trusted recovery utility.
Protect local identity.key and never send it in a report. A plan can contain
sensitive local paths. Only apply plans from trusted storage.

If a directory sync or a bookkeeping update fails, check the physical result
before retrying. Do not discard staging or overwrite an existing seal.
Retrying an approved save or copy checks private operation records and
revalidates the physical directory and signed bytes. Journal text cannot
authorise a write. Permanent deletion validates
the exact list, vault, file identities and observations under lock. Each entry
moves to a private staging name before descriptor-relative removal. The
operation can be partially complete on interruption. Never infer successful
erasure from the lack of a visible model.
Native Windows mutations remain disabled. Online saves send explicit searches,
repository names, revisions and requested file paths to the Hub or approved
delivery hosts. Only explicit save --use-hf-token requests use HF_TOKEN.
An additional --allow-hf-token-file permits the fixed Unix cache location
when HF_TOKEN is absent. The file must be private, single-link and owned by
the current user. Symlinks and group or world writable cache directories
are refused. Plans bind the chosen source without the secret. Preview also
sends the selected token. The token is restricted to initial requests to the
official Hub origin. Redirects are anonymous. Keep private data out of queries.
Access restrictions stop the transfer. Licence metadata provides information
and grants no sharing permission. Use RELIQUARY_OFFLINE=1 for local work.

Direct downloads require anonymous HTTPS on the standard port, a public IPv4
destination, canonical ASCII path, binary MIME type and known positive length
on HEAD and GET. The client pins the resolved address per attempt and refuses
redirects, credentials, queries and fragments. Use the official Hub workflow
for Hub repositories. The URL can be visible to the local shell and process
list. Plans include a digest of the URL and the filename is preserved.
Never supply a secret link. A strong ETag binds requests when available.
Without an independent checksum, a server can silently substitute bytes.
Model licence labels do not control eligibility. Access restrictions still stop
the operation. No alternate origin is contacted automatically.

An explicit --alternative-for requires public, ungated pinned metadata with
a matching SHA-256 and a clean missing-object response from the official
file path. Only EntryNotFound with 404 or an unambiguous 410 is eligible.
Redirects, ambiguous errors and access challenges stop this workflow.
The storage identity remains a separate web archive. A checksum mismatch
allows one isolated retry within the planned allowance. Access checks run
again before contacting the alternate host.

Offline kit media uses a separate public Ed25519 key supplied on each
invocation. Do not rely on a nearby key file or a key from a saved plan.
The key is encoded as ed25519: followed by standard padded base64.
The detached kit.sig is standard padded base64 without a newline. Verify it
over the ASCII domain string `Reliquary-ai recovery kit v1`, a single LF,
then the exact kit.json bytes. The bounded JSON object contains version 1,
a nonempty list of unique supported target triples in targets, the positive
archive size in bytes in size, and its lowercase SHA-256 digest in sha256.
The kit ID is the SHA-256 of kit.json. The CLI never extracts the archive.
A valid signature verifies the supplier's statement under the selected key.
It cannot establish that the software is safe or operational.
