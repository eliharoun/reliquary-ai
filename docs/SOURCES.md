# Resolution, transfer and imports

## Contract

A source supplies metadata and bytes. Only the host can approve paths, persist staging, seal or repair. Internal jobs bind to an exact resolved identity. Use an adapter for dynamic plugins later. Preserve a cancellation and rate-control hook from Stage 1.

```rust
pub trait Source {
    fn kind(&self) -> &'static str;
    async fn search(&self, query: &str) -> Result<Vec<Candidate>>;
    async fn resolve(&self, reference: &ModelRef) -> Result<Resolved>;
    async fn open(&self, file: &RemoteFile, range: Range<u64>) -> Result<ByteStream>;
}
```

Range is half-open. ByteStream exposes status, final origin, validated response headers and a bounded async stream. RemoteFile carries canonical path, size, optional algorithm and digest, representation validator, source identity and role. A short-lived link is never the identity. Resolved carries full revision or immutable source evidence, publisher, original maker if established, candidate provenance, licence, gate, capabilities and full file inventory. Errors separate source denial, unavailable, throttled, inconsistent, cancelled and local I/O.

## Hugging Face adapter

Before task 1.6 relies on external behaviour, run the public, unauthenticated contract check in RELEASE.md. Use versioned recorded fixtures offline for CI. Escape identifiers as path segments and queries as parameters. Validate configured endpoints and all redirects.

| Need | Intended request |
| --- | --- |
| Discover | GET {endpoint}/api/models?search=…&filter=gguf&sort=downloads&limit=50 |
| Resolve | GET {endpoint}/api/models/{repo}/revision/{revision}?blobs=true |
| Transfer | GET {endpoint}/{repo}/resolve/{full-commit}/{path} with Range |

Use https://huggingface.co unless HF_ENDPOINT is explicitly set. Resolve branch or tag to the full 40-character hexadecimal sha, then fetch only by that commit. Read siblings[].rfilename, size, blobId and lfs.sha256. Record raw SHA-256 from LFS when available. Otherwise verify Git blob IDs over ASCII `blob `, decimal unpadded file length, a single NUL byte and unmodified content. Use SHA-1 for 40 digits and SHA-256 for 64. Always compute independent local SHA-256. Unrecognised evidence is unknown. Do not confuse ETags with publisher checksums.

Runtime token order for an authorised request is HF_TOKEN then ~/.cache/huggingface/token. No real credentials in development without owner approval. Scope tokens to the explicitly authorised HTTPS origin. A custom endpoint needs separate opt-in for credentials. Never forward to another origin, fall back to cleartext, expose a token in arguments, persist temporary links, or include secrets in plans, UI, journal, exceptions, headers or traces. Bound redirect hops. Restrict web-source redirects to permitted destinations. A loopback fake server in tests receives only synthetic credentials.

Treat HTTP 407 and the presence of Proxy-Authenticate or WWW-Authenticate as access restrictions before interpreting redirects, retry delays, success or file absence. This includes a 404 with EntryNotFound and an authentication challenge. Stop without contacting another source.

Read X-Error-Code and sanitised X-Error-Message. Distinguish GatedRepo, RepoNotFound, RevisionNotFound and EntryNotFound. A 401 may mean private or missing. Report both possibilities and the official access page. Do not treat absence of information as permission to bypass a restriction.

| Observation | Response |
| --- | --- |
| Source 401/403, explicit gate, sign-in, licence acceptance, terms or identity check, 451 | Stop with 10. No mirrors or alternate search. This takes precedence over retries, including ambiguous responses with restriction indicators. |
| Expired short-lived storage URL | Only with evidence of expiry and no gate indication, request a fresh link once through the same authorised source and pinned file. A continued denial stops. |
| 429 | Honour Retry-After including date or seconds and allow cancellation. Suggest an optional authorised account token. No automatic account interaction. |
| 404, 410, persistent 5xx or connection unavailable | Explain the missing revision or file. Offer known legitimate sources only if there is no gate. No automatic switch. |
| Alternative bytes | Match original trusted checksums. Without comparable evidence require a new, explicitly unverified archive plan. Never substitute it into an existing identity or label it verified. |
| Mismatch | Discard untrusted progress for that file according to the approved replacement policy. Retry once from the identical version, then stop. |

Check redirect paths, query names and selected interaction fields for sign-in, terms acceptance, consent and identity checks before following even same-origin or unexpired links. Classify decoded components without rewriting the request. Reject control characters and unresolved nested percent escapes after three decoding passes on each inspected component. Query pairs have already undergone URL form decoding. Do not interpret opaque signature values, download filenames or ordinary licence labels as interactive prompts.

Inspect up to the first 4096 bytes of each accepted Hub or direct file response, including independently fetched suffixes. Treat recognised HTML pages, leading access prompts and explicit denial messages in JSON error envelopes as restrictions. Inspect ignored ranges before a full-stream restart. A visible challenge survives a short read and outranks checksum mismatch recovery. Apply the existing stricter markup and phrase checks at the beginning of a direct binary file. Replay accepted bytes exactly once for validation and hashing. Keep payload accounting and rate limits on the underlying reader.

For Hub and direct model requests, stop on a challenge status or header immediately. Check up to 4096 bytes of remaining HTTP 4xx and 5xx error bodies for explicit access prompts before reporting absence, rechecking preconditions or retrying. This includes 404, 410, 412 and 416 responses to range requests. Treat complete JSON strings in error responses as data, including escaped text. For successful file responses also check nested values in JSON error fields even when another field appears first. Inspect repeated fields in order so a later value cannot erase a denial. Retain recognised denials from complete strings and the visible text of a final cut string even if the surrounding object is incomplete. This screening never repairs or replaces payload bytes. A generic maintenance page in a transient response can still be retried. A cut error body keeps the status and retry delay unless the received prefix shows a denial. A stalled error body pauses transfer after five seconds. Concurrent Hub requests that have yet to dispatch wait for error checks on that client. No error body enters the archive, messages or progress records.

This bounded check supplements status, header, origin and integrity checks. It cannot recognise every response language or encoding, or a prompt outside the inspected prefix. Ordinary model cards discussing terms and licence labels alone do not indicate a gate.

For transient responses, compare the server delay with exponential backoff plus jitter and wait for the longer interval. Round future HTTP dates up to whole seconds. A decimal delay larger than the parser, millisecond counter or host clock can represent pauses the transfer with exit 5. Do not retry early. A restriction still takes precedence over any delay. A paused transfer needs an explicit resume and the usual source and approval checks.

For approved Hub saves, check the locked profile and named vault writer immediately before metadata and payload dispatch, including redirect hops, retries after backoff, parallel ranges and revision rechecks. Stop the transaction on loss of that authority. Recheck after reading a complete range before committing its bytes. For approved direct downloads, recheck the writer before DNS, every HEAD attempt and every full or ranged GET. Apply the same check when confirming a missing original Hub object for an alternative. The disposable TLS cases in tests/hub_scope.py substitute either the vault or the profile before responding to the first request.

Concurrent Hub ranges on one client share a monotonic retry deadline. A response can extend that deadline or pause further requests. Check the deadline before dispatch, including after a redirect, and recheck cancellation and pauses during waits. Continue inspecting in-flight responses for access restrictions. Keep automatic transport retries disabled on Hub and direct model clients so the application controls retries.

Direct anonymous HTTPS requests check offline mode before resolving the host. The caller waits up to 12 seconds for the system resolver and polls for cancellation at most every 100 ms during that wait. A lookup that outlives cancellation keeps its slot until the OS returns. Each process permits eight outstanding direct lookups, with no queue. Late answers cannot initiate requests. Only checked public IPv4 addresses on port 443 reach the pinned client.

## Selection by name and role

1. Accept curated family names such as qwen, explicit publisher/repo, revision, web address or approved local folder. Store alias, maker, uses, trusted uploaders, ready and original repository references, optional role overrides and editorial rationale in data/models.toml. Store plain-language notes and evidence links in data/licences.toml. Treat bundled data as versioned editorial inputs. Live sizes and pinned revisions control the plan.
2. For an unknown name search only on request. Rank exact match, then known maker/trusted uploader, then downloads with a deterministic tie-break. Show actual uploader separately from maker. Label unverified third parties “unofficial copy”. Never claim a converter is the original maker.
3. Classify primary weights, shards, vision projector, adapter, base dependency, speculative helper (including MTP and DFlash), tokenizer, configuration, template, licence, model card, indices and optional files. Use metadata, paths and bounded headers where available. Never select a projector or helper as main just because it ends in .gguf. Treat ambiguity as a choice.
4. Group split files such as -00001-of-00003.gguf by exact parent, variant and total. Require all indices exactly once and a consistent header set. Validate safetensors index references and dependencies. Choose one primary GGUF, preferring Q4_K_M, nearest four-bit, Q5 then Q8. Include all its shards and a matching projector when images are selected, preferring F16 then Q8, then a known compatible alternative. Do not mix unrelated encodings or roles.
5. Offer at most three top-level choices when available, “For chat”, “Publisher’s original files” and “Both”. For supported vision show “Chat and images” as the ready choice or a refinement, with the size change. Both creates two independent seals, a combined plan and per-object outcomes. A partially successful request must report the incomplete selection. Never call a downloaded variant tested before Stage 2 proof.
6. Find originals using a confirmed base_model or curated maker mapping. Pin the original repository independently. Preserve safetensors, indices and associated small text, all relevant configuration, licences, descriptions, tokenizer and chat assets including extensionless files. Permit embedded GGUF evidence. Do not assume originals are full precision. With safetensors present skip redundant .bin, .pt, .pth, .ckpt, .h5, .msgpack, .onnx, original/ and metal/ payloads by default. Check dependencies before exclusions.
7. Accept --variant, repeated --include and --exclude portable glob filters. Apply role defaults, explicit includes then excludes. Show each omitted file and byte count in details and JSON, summarise by reason in plain text. Never deduplicate distinct required paths merely by hash. If a required file is excluded or unavailable, block the claimed capability. An explicit archive-only plan may store a known incomplete collection or unsafe-only format with conspicuous limitations. Never fetch missing dependencies outside the approved plan.
8. Show exact download, existing reusable bytes, final size, recovery overhead, temporary peak and predicted free space, fit estimate, licence summary and outstanding terms. Unknown licence text gets “Custom or unknown licence. Review the source before sharing.” Include a safe public reference. A matching hash confirms identity only. If there is no evidence for some files, say which ones. No silent capability downgrade after download. Replan when material facts change.

### Retrying a sealed Hub selection

The CLI resolves access and publisher evidence again for every item. Only a confirmed location on the same pinned vault is eligible. Match the signed source, revision, variant, licence, file list, sizes, roles and publisher evidence. Verify the independent local pin, payloads, recovery data and any pack SHA-256. Git objects require a separate digest with the blob header. Bind the observed files and signed identity to the preview and check again under the writer lock. A changed observation invalidates approval. An exact match keeps its model ID and requires zero additional transfer and staging bytes. Scoped callers retain their existing permissions and transfer accounting.

### Curated family selection

The four aliases in `data/models.toml` pair an existing planner inventory with an independently pinned publisher revision. The publisher mapping was checked against the GGUF repository’s base_model metadata. The planner’s ratings and rationale apply to that inventory. A public lookup fetches both pinned inventories, checks source access and computes the selected bytes from the returned evidence. An explicit variant requests only its selected sources. The images refinement requires exact agreement with both curated weight and projector identities. Both selects the text GGUF and the original separately.

For other CLI terms, request up to 50 GGUF results and rank by exact basename, known maker or trusted uploader, descending downloads and repository ID. Deduplicate ASCII case aliases and inspect up to three results. Only an exact curated repository and revision receive maker credit. Keep the agent’s literal, scoped search separate. It gets no access to additional metadata requests.

### Reviewing omitted files and licence labels

Group the exclusions in each Hub plan by reason, summing byte counts without wrapping. Keep the full list in JSON and detailed output. Use the pinned tree as the public source reference. For resolved public search results and plans, match the complete label against `data/licences.toml` ignoring ASCII case. Localised note keys refer to English text in `locales/en/bootstrap.ftl`. Only bundled links can become licence references. Missing, compound or unfamiliar labels receive the custom licence warning. The brief notes do not establish that a label is accurate or covers every file. Access restrictions apply separately. Never open the links automatically.

### Selected payload paths

Check the selected names after filtering and before starting a transfer. Repeat the check at staging and when building an inventory. A writable payload has 1 to 65,536 files, at most 64 components per file below `files/`, at most 4096 UTF-8 bytes including that prefix and at most 16 MiB of SHA256SUMS lines. Account for two spaces and the final LF on each line. These are writer limits. A valid name outside those limits may still appear in an exclusion list. Directory traversal retains and rechecks ancestor identities while sharing handles across descendants.

Check portable name collisions using a flat list sorted by normalised, case-folded components. A separator sorting before every valid name byte keeps descendants together. Compare adjacent paths for duplicate names, differing original spellings of the same directory, and file versus directory conflicts. Preserve the original spelling in the archive.

## Safe parsers

- GGUF v2 and v3. Check magic, supported endianness and version, u64 tensor and key counts, typed key/value pairs, strings, arrays, alignment, tensor names, dimensions, types, strides or encoded block sizes and offsets relative to the aligned data start. Check every multiplication and addition. Reject duplicate/conflicting fields, overlap, truncation and ranges outside the file. Unknown layouts cannot be sent to an engine.
- Read general.architecture, architecture-prefixed context_length, block_count, attention.head_count, attention.head_count_kv, attention.key_length, embedding_length, tokenizer and chat metadata. Allow per-layer arrays with exact length. Keep parsing independent from memory estimates and runtime decisions.
- Safetensors begins with little-endian u64 header length then bounded UTF-8 JSON. Validate dtypes, shape products, unique names and data_offsets relative to payload, including valid zero-sized tensors. Reject overlap, holes outside the format contract and out-of-file spans. Never load model weights into the parser.
- Limit metadata pairs to 65,536, individual strings to 16 MiB, tensors to 1,000,000, safetensors header to 100 MiB and GGUF array nesting to one. Also bound aggregate allocation and processing by actual file size and explicit budgets. Do not allocate solely on advertised counts. Malformed or unknown material may be preserved inertly only through an approved archive plan.

## Transfer and restart

- Use plain HTTP semantics over HTTPS for remote requests. No default Xet dependency. Up to three active files, up to four nonoverlapping ranges for a file larger than 256 MiB and eight connections total including retries. Limit memory and queues. Stream directly to positions in a staged .part file. Sidecars live outside the final file tree.
- Request identity encoding. Convert [a,b) to bytes=a-(b-1) only when b>a. Validate 206 Content-Range start, inclusive end, total length and actual bytes. Reject overlaps, gaps, extra data and encoding changes. Use strong validators and If-Range where applicable. A pinned immutable representation with independently trusted digest must still pass whole-file verification. Never splice responses on a weak ETag or size alone. When identity cannot be established, use one stream and restart safely if interrupted.
- A 200 response to a range must never be appended at its requested offset. Cancel other writers, isolate prior progress and switch to one validated full stream. Re-resolve on 416. Retry on a moved branch only by the approved original commit. For changed representation or size explain invalidated work and replan when identity changes. Preserve all unrelated proven work.
- Every 8 MiB per active range and at end or graceful pause, sync covered bytes then replace .part.json. Include job ID, revision, file identity, strong validator, expected size, completed half-open ranges with independent received digests and generation. Rehash claimed ranges on restart. Ignore sparse holes, uncommitted tails and unverified state. Reuse all proven durable checkpoints. The uncommitted tail can be retransmitted. Never guarantee exact-byte resume on a server without ranges.
- For pinned Hub and direct HTTPS transfers, compare checkpoint ends with the length of the exclusively held part. Validate the identity and geometry of all claims, including absent ranges. Rehash the complete prefix, then fetch from the first incomplete range. Leave the existing checkpoint record in place until a replacement range has synced. A shorter file alone never establishes reuse. A read or metadata failure remains a storage error.
- The last range in a newly written private checkpoint list has a transfer object. It records the committing job UUID, expected size, revision, validator digest and generation. For Hub files use the exact commit and SHA-256 of the typed publisher evidence. For direct files use the independent SHA-256 as the revision and hash the strong ETag as received. Do not persist the raw ETag or URL. Advance generation once per synced range including replacement ranges. Read older lists with the range count as the initial generation and upgrade only on the next commit. A previous job ID describes the writer and conveys no approval. Verify the source and range data independently every time.
- While a Unix transfer holds the part lock, retain the original payload and checkpoint handles and stamps. Require a private staging directory and single-link owner-only 0600 files. Check the recorded absence of a checkpoint too. Stop on a changed observation. After syncing a range, recheck the original checkpoint before replacement and read back the new checkpoint before reporting progress. Reopening after interruption still requires rehashing each reused range.
- For pinned downloads with extra bytes beyond the expected file size, retain those bytes in staging. Hash and archive only the exact approved prefix after transfer verification. Bind the complete staged file identity, physical length and timestamps during rechecks and copying. Keep ordinary local imports and unpinned streams on whole-file verification. This exception applies only to staging. Extra bytes on a sealed file still require the normal damage and recovery workflow.
- Retry transient failures with 1, 2, 4 seconds doubling to 60 plus jitter. Respect longer server throttles. Reset after meaningful progress. After ten consecutive failures pause with exit 5 and give the exact resume command. Check space before each allocation and periodically while writing. Stop before exhaustion with exit 8. Preserve exit 8 when the filesystem reports a full volume, exhausted quota or file-size limit during staging or checkpoint replacement. Treat permission and device errors separately. Ctrl+C once initiates bounded cancellation and returns within two seconds under responsive I/O. Twice stops immediately. Leave recoverable staging and return 130. Never mark unflushed work durable to meet a deadline.
- Preserve a hook for a shared token bucket and allowed time window in Stage 3. Local operations never start a network request unless separately requested. Honour offline mode before DNS, token acquisition or a request.

## Existing collections

`add --discover` inventories only approved roots and offers a read-only preview. Show models, source location locally, matched existing content, missing companions and incremental cost. Do not scan entire disks on launch. `add <folder>` and selected discovered items copy into staging. Prefer copy-on-write when safe. Verify source and destination independently and never link, move or edit the other program's files. Allow custom roots. Online comparison with a publisher is a separate, explicit choice.

| Source | Resolution and safeguards |
| --- | --- |
| Ollama | OLLAMA_MODELS or ~/.ollama/models. Parse manifests-v2/ and manifests/. Resolve application/vnd.ollama.image.model and applicable licence, template and projector layers to `blobs/sha256-<hash>`. Enforce digest grammar and verify every referenced blob. |
| LM Studio | `~/.lmstudio/models/<publisher>/<model>/` or a user-selected folder. Validate every shard and companion. |
| Hugging Face cache | HF_HUB_CACHE or ~/.cache/huggingface/hub. Read `snapshots/<commit>` and resolve cache-local links to regular blobs. Reject escape, missing blobs and moving source files. Check 40-digit Git blob IDs with the Git header and 64-digit SHA-256 blob IDs against raw bytes. Always compute independent SHA-256 for the archive. Bind the snapshot directory identity and complete path mapping to the preview and recheck at publication and on retries. |
| Arbitrary folder | Classify weights and companions, calculate independent source digests, preserve relative paths. Source digest alone does not confer publisher verification. |
| Web link | A direct file needs stable size and safe name. Support an explicit reference digest. Reject ambiguous dynamic content or unbounded downloads without a new bounded plan. Do not persist private URL components. |
