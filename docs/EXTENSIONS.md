# Stages 3–5 • Planning, agents and expansion

Retain the same action, trust, approval, network, filesystem and format contracts. Later stages cannot reinterpret safety or introduce unauthorised shortcuts. Implement in BUILD.md order.

## Stage 3 • Simpler preservation

### 3.1 Space planning

`reliquary save --plan 250GB --for coding,writing` is a read-only proposal. Accept coding, writing, vision, translation and small-laptop with data-driven aliases. Use curated ratings with reasons and versioned sizes from approved resolution. Offer cached estimates offline with an as-of date. Show what must be refreshed before applying. Include engines, data, actual repair overhead, temporary peaks, safety reserve and existing checked material. Separate memory requirements from capacity.

Choose between protection-first and broader coverage. Default to protection-first for user-marked high-priority models. Reserve space for missing independent second copies on identified different devices. If a second drive is missing, show unresolved risk and the required extra capacity. Never count projected copies as verified. Then choose the best-rated feasible model for each requested use, avoiding duplicate fulfilments. Fill remaining space with a bounded knapsack at 1 GB steps rounded conservatively. Verify exact per-volume costs before proposing. Break ties deterministically by utility, lower bytes and canonical identity. Explain each choice, skipped item and what survives loss of either disk. Apply through separate pinned save/copy plans.

#### Current offline catalogue

The embedded [catalogue](../data/models.toml) records the selected file inventories from anonymous, revision-pinned CLI previews. Ratings from 1 to 5 express editorial suitability based on the intended use and package size. The reasons refer to [Qwen Coder](https://huggingface.co/Qwen/Qwen2.5-Coder-1.5B-Instruct), [Qwen Instruct](https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct), [Qwen 3.5](https://huggingface.co/Qwen/Qwen3.5-2B) and [SmolVLM](https://huggingface.co/HuggingFaceTB/SmolVLM-500M-Instruct). The ratings provide no measured capability or compatibility evidence.

The planner checks candidate subsets for up to twelve entries. It maximises the number of requested uses covered once, then their combined ratings, then favours lower peak bytes and canonical repository order. A checked seal can supply existing weights and projector together by exact SHA-256 and size. This avoids another download estimate for those inputs. The default reserves missing priority copies by estimated peak bytes before applying whole-GB rounding to optional choices. Prefer more priority copies, then fewer bytes, then canonical content IDs. Charge at least the normal new-copy staging budget even without a selected destination. Include transferable signed generation history and recheck its digest at the end of the scan. A hypothetical drive has no known allocation unit, so recheck against the real volume before copying. With `--broader` primary use coverage comes first. Remaining backup and additional model choices use separate conservative 1 GB knapsacks. Only primary choices count towards coverage.

With `--to`, the planner compares the same physical disk evidence as `list --verify-backup` before and after inspection. A missing match leaves independence unconfirmed. A selected destination with shared or unknown backing receives no proposed backup bytes. Existing copies on distinct volumes with unknown physical backing report `unknown_backing` when both copies pass. Only a current accepted, pinned, intact copy on a confirmed separate disk removes that model from the priority second-copy capacity estimate. The planner rechecks model snapshots, destination acceptance, registration, the profile directory and vault generations. The result is a point-in-time estimate. It never changes copy history or grants approval. Without a selected destination, backup proposals are hypothetical.

An explicit version and independent signer enable an offline engine estimate on the selected vault. With a separate input directory, review the entire installation using the ordinary install checks. Reserve the actual staging peak before fitting backups and models. An existing version conflicts with a new install. Without an input directory verify the installed signed source, requested targets, matching commit and recovery sets before charging zero additional bytes. An unrequested engine remains unknown. A passing storage review does not establish loader safety or launch permission.

An engine estimate above the reserve-adjusted budget reports a shortfall and leaves no space for new proposals. Without `--to` it is a hypothetical capacity. A registered destination caps the budget to observed free space and adds allocation slack. The sum of `volume.proposed_bytes` for copies and `new_peak_bytes` for models must fit the reserve-adjusted budget after subtracting any requested `engine_bytes`. The reported repair bytes include both indexes. The memory floor uses 120% of weight bytes plus the projector and excludes context. Repeat the displayed pinned preview with the desired vault selected and review the current source, files and licence before a separate save. No preview grants transfer permission.

### 3.2 Source changes

The Mac gallery manages the same per-vault daily consent as the CLI.
Resolve targets locally from the connected vault and profile. Show every
repository and pin before enabling or changing the scope. Never accept
targets from the renderer. Bind the offline approval to the selected vault,
profile and reviewed catalogue. A revoked or changed grant cannot authorize
the changed scope. Allow revocation without rebuilding the target list.
Only the online CLI dashboard and explicit open command perform automatic
checks. Gallery startup, browsing the bundled catalog, reading alert status
and editing permission send no requests. Keep one-time checks separate.

Hold the private writer lock through manual and opening checks. Verify the
named profile, host, vault generation and private catalogue before and after
each metadata lookup, including the separate pinned revision request. Recheck
immediately before dispatch after every retry delay. For each pinned target,
reopen the supplying model folders and confirm directory identities, signed
records and local trust pins around both requests. Repeat those checks for
all pinned targets when saving the attempt or history. Enforce
the manual plan lifetime throughout. Abort on replacement even when catalogue
bytes match. Guard the attempt and history writes with the original file stamp
and read back the saved bytes. An interrupted daily check retains its recorded
attempt so reopening cannot silently repeat the disclosure.

`save --later <model>` stores a local wish-list entry. `check --sources` compares availability of the pinned commit, the current default version, licence evidence and gate for stored and wished-for items. Opt-in checks on opening run at most once per day while online. No background daemon. Key notices by source, observed change and prior state. Notify once per transition and permit history. Transient source failures never prove removal. Never delete, update, acquire or seek alternate gated copies automatically.

Public checks use an anonymous Hub client that refuses metadata redirects. After a successful default revision lookup, a different saved commit is checked at its exact revision endpoint. Only a direct HTTP 404 with a single `X-Error-Code: RevisionNotFound` and no conflicting access, retry, redirect, message, encoding or media-type signals sets `pin_available` to false. The negative response must also end within the inspection window (under 4096 bytes). Accept an empty body or a strict JSON object with just one error string matching RevisionNotFound or Revision not found without regard to ASCII case. All other bodies leave the result uncertain. A positive observation requires matching public snapshot metadata. An ambiguous pin response leaves the baseline and history unchanged. A later positive observation can therefore report recovery once. This is evidence about public metadata at check time. It cannot establish permanent removal or access to the weight files.

### 3.3 Starter packs

Store a versioned TOML pack with name, description, optional use notes, source type, repository, exact commit, selection, every required path, length and SHA-256. Export no secrets, local paths, executable settings or signed URLs. Reject inputs with unknown mandatory semantics, duplicate entries, excessive counts, unsafe paths or unsupported sources. Show totals and licence conditions. Resolve via normal source and gate policy and verify exact expected hashes. Explain non-reproducible local-only material. A differing result is a failure, never a silent upgrade.

```toml
format = 1
name = "Example collection"
description = "Illustrative structure. Replace placeholders before use."

[[models]]
source = "huggingface"
repo = "maker/example"
revision = "<full-commit>"
variant = "q4_k_m"
files = [{ path = "model.gguf", size = 1000, sha256 = "<64-hex>" }]
```

Export checks the complete inventory from one vault, rescans each pinned publication and verifies the original snapshots after preparing the TOML. Local approval binds the vault and profile directory identities, descriptor, model locations, signed records and observed file identities. Replacing a payload with identical bytes invalidates that approval. None of this local binding data enters the portable pack. Check the locked profile, complete model list, original snapshots, vault generation, named destination parent and approval expiry before staging, after syncing the temporary file and after the exclusive rename. If the final check fails, report failure and leave the file for review.

### 3.4 Rate and time windows

The HTTPS build enables Jiff's platform time-zone bundle for Windows. The scheduler resolves the system zone locally and refuses an unavailable zone. It never substitutes UTC for an unknown local schedule. Offline recovery does not need the bundle.

An aggregate token bucket enforces `--limit 5MB/s` across all files and ranges in the job. Test steady-state throughput within 10% when the source can saturate it. `--between 22:00-07:00` uses local civil time, inclusive start and exclusive end. Handle midnight, timezone changes, daylight-saving transitions and sleep. Pause with durable progress outside hours. Resume while the process remains open. Do not run a service or discard approvals for the same continuous job. Revalidate changed sources.

The local TLS rate test measures committed progress after the first 8 MiB of a single file and of a nine-file job. The second measurement includes file transitions so a new burst allowance for each file can fail the test.

The Hub and resumable direct HTTPS readers poll the schedule during pending payload requests and pending response body reads. A window interruption drops the request or stream and allows the HTTP driver to process the closure while waiting for the next window. Completed checkpoints remain available. Reopening checks source metadata before requesting further payload bytes. The local TLS trial uses a real minute boundary with separate stalls before headers and during a body, observes connection closure, interrupts the clients and checks checkpoint reuse. Two additional downloads keep the original process open across a one-minute closed interval. After that interval the server must see fresh metadata checks and only the missing range for an unchanged file. A changed validator must prevent further payload requests. The trial makes no change to the system clock.

The Mac gallery may explicitly save one signed local shortcut immediately
after a cancelled or paused anonymous Hub transfer. Only the worker's
consumed review supplies the fields. Retire the opportunity on the next
request. Bind the choice to the profile, vault root, descriptor, receipt
and opaque transfer slot, including its absence before staging starts.
Leave the ordinary opaque work hints unchanged.
Never persist the plan, credentials or download authority in the shortcut.
Viewing and restoring must work offline. Fetching the exact revision
requires an explicit request and a new review before downloading.
Refuse replacement of an existing shortcut. Removal requires the
current digest and typed confirmation, even without the vault connected.

### 3.5 Runtime switching

Route by authorised model identity. Keep one runtime per loaded model while resources allow. Account for active requests, compatible context and backend. Use least-recently-used eviction among idle instances only. Default idle timeout ten minutes, configurable. Queue within a bound, cancel disconnected work, emit protocol-valid keep-alives, never unload mid-reply and use 503 with Retry-After when a model cannot fit or the queue is full. Never silently substitute a model.

The [scheduled gateway](RUNTIME.md) supports owner cancellation and bounded shutdown. A model stays charged until its supervisor confirms exit. A timed-out shutdown can be retried with access already revoked. The [two-client Ollama trial](RUNTIME.md#queue-a-second-client-against-a-different-model) uses generated weights or [two pinned public models](RUNTIME.md#queue-two-public-models), a test adapter and explicit gallery approvals. The [watcher coordinator](RUNTIME.md#coordinating-runtime-watchers) has exercised eviction and reuse with disposable child processes. The CLI and gallery support [ordered two-model comparisons](RUNTIME.md#ordered-two-model-comparisons) with a separate credential per turn. Production switching remains unqualified.

### 3.6 Shrink and conversion

GGUF selection for provider import, fit, runtime preparation and shrink previews checks declared tensor totals across each complete variant. Declarations may be absent on individual shards. Every supplied value must match the sum of the tensor counts for that variant. Plain archive preservation can retain an ineligible set.

The output comparator tracks parent shard indices independently of filenames.
Require one complete set with a consistent shard count. When present,
`split.tensors.count` must be a positive 32-bit integer equal to the total
number of distinct parent tensors. Reject that field on unsplit files.

Eligible GGUF inputs are F16, BF16 or Q8. Reject four-bit and lower and all unknown or unsupported inputs. Explain quality and space effects, including both versions and work space. Use a tested llama-quantize --target-size invocation to choose the largest verified compatible result estimated to run well, otherwise the largest that fits. Validate actual size, output header and measured eligibility. Never overwrite the parent.

Before offering a shrink target, compare typed metadata across all GGUF
parent shards using the same keys and byte limits as output comparison.
Accept metadata supplied only on the primary shard. Reject conflicting
values even when the tokenizer strings have the same length. Q8 weights
require quantization version 2 to be eligible. Other positive versions
remain inspectable as archives. The preview compares header bytes without
an extra pass over tensor payloads.

The read-only shrink preview accepts optional --on and --context as in fit. A target requires a single eligible variant, declared context and known cache geometry across shards. Compute the smaller weight ceiling from the same memory allowances as fit, including the cache and working memory floor. Keep the result strictly below the original weight size. Search down to the largest byte count that also fits the free space on the staging volume using the ordinary archive allocation calculation for one model.gguf plus licence and card files. This includes the allocation unit, repair windows, two permanent indexes, a scratch index, metadata and the reserve. A zero ceiling means no budget for a positive weight file. Treat this as a planning limit only. Output and workspace measurements remain unknown until a verified tool runs. Check the scanned file observations, local pin and vault generation again after inspection.

For each GGUF target, report a lower bound in `minimum_layout_bytes`. Count shared immutable metadata once across shards, the required quantization version, all tensor descriptors and each tensor’s smallest accepted size for its row width, including unchanged storage. Compare default alignment with the smallest permitted explicit alignment including the extra metadata pair. Allow any tensor to come last without trailing padding. Return null if no tensor can shrink. Refuse output comparisons when the bound is absent or exceeds the ceiling. Keep tool and matrix inspections independent. This bound cannot establish conversion quality or predict tool output.

The pinned [llama.cpp sizing implementation](https://github.com/ggml-org/llama.cpp/blob/7b923e60af99239b876f33c192b736623ab573cf/src/llama-quant.cpp#L3488-L3571) requires an importance matrix even in dry-run target-size mode. Never infer support from the argument parser alone. The [writer](https://github.com/ggml-org/llama.cpp/blob/7b923e60af99239b876f33c192b736623ab573cf/tools/imatrix/imatrix.cpp#L950-L1036) can include private dataset paths. Never echo or persist them in reports.

The pinned [quantizer](https://github.com/ggml-org/llama.cpp/blob/7b923e60af99239b876f33c192b736623ab573cf/tools/quantize/quantize.cpp#L753-L771) can record the first calibration dataset basename in output metadata. Project a private matrix during validation by replacing the complete dataset array with one string `x`. Recompute header padding using the declared alignment and preserve the payload exactly. Return the projected `private_sha256` and `private_bytes` without writing a file. Continue to compare supplied hashes to the originals. Private staging must discard incomplete output, check the projected digest and keep the original matrix out of the tool process.

The CLI `shrink MODEL --check-imatrix DIR --dry-run` and the Mac gallery’s one-use native picker accept only a separate folder containing `imatrix.gguf`. Keep this check exclusive of output comparisons and tool selections. Require a confirmed intact parent and the same single GGUF selection as sizing. Recheck the folder identity, exact contents, open and named stamps, model snapshot and vault generation. Hash the complete matrix and report aggregate counts. Never grant launch, calibration trust, quality or full coverage on a structural match.

Accept expected SHA-256 values only as a pair for the original weight and the matrix. Reject malformed values and fail closed on either mismatch. Return both digests and set `hashes_matched` only on successful comparison with supplied values. A comparison confers no persistent approval.

Accept a bounded GGUF v3 subset up to 1 GiB. Require the imatrix type, dataset array and positive chunk metadata. Match every group to a parent tensor by exact name, width and expert count. Require paired F32 squared sums and counts, matching optional sums and supported statistics. Reject duplicate members, ambiguous packing, nonzero padding, nonfinite values, negative squared sums and nonpositive or fractional counts. Read the payload in bounded slices. The ordinary size preview does not open a matrix.

The CLI `--check-output` dry run and the offline Mac gallery’s single-use native folder picker each accept one separate directory containing exactly `model.gguf`. It requires a verified full parent, one complete eligible variant and a positive size ceiling. It compares the combined shard tensor set by name, rank and ordered dimensions. No tensor may grow. At least one must shrink using a supported quantized encoding. Quantized tensors require version 2. For each tensor with unchanged encoding the SHA-256 of its payload must match the parent by name, even across reordered or merged shards. Stream the payloads with a 64 KiB buffer only during output comparison. A changed encoding still requires independent conversion and quality evidence. The stricter parser checks aligned packing with zero inter-tensor padding and accepts only an exact end or zero padding to the next alignment. Compare SHA-256 of each raw typed metadata value, including tokenizer arrays and chat templates, across shards and output. Only alignment, file type, quantization version and the split bookkeeping fields may vary. The output must be unsplit.

Use the same parent evidence for space planning and the candidate's projected content ID. Refuse inconsistent licence and card roles, a licence reference to a different kind of file, and collisions with model.gguf under portable path rules. For a checked output, calculate candidate.projected_content_id from canonical SHA256SUMS lines in signed-record path order. Include files/model.gguf and retained licences, notices and cards with their original paths and verified hashes. Reject an unchanged parent content ID. Never treat this projection as a signed record or evidence of tool execution.

Hash the candidate through the original file handle. Check file stamps, directory contents, parent snapshot, local identity, vault generation, allocation unit and free space again before reporting. The nested estimate and repair and peak costs use the actual candidate length. `measured`, `qualified`, `quantizer_verified` and `execution` stay false. This cannot prove the values of transformed tensors, producer identity or execution eligibility. A separate verified conversion and measurement path is required for a derived seal.

`engines add convert-kit` stores verified per-target standalone Python, pinned offline packages, hashes, licences and the trusted matching llama.cpp conversion script. Test without internet or user Python modules. Only safetensors can enter this conversion workflow. No downloaded model script, arbitrary plugin import or remote code. Use isolated execution with minimal read access. Seal results under source.kind derived with parent content ID, tool versions, digests and exact settings. A conversion failure leaves the original intact.

For Mac output checks, bind the active vault, confirmed parent and any saved child by ID. List only signed relationships, then recheck both payloads before reporting a comparison. Never accept a folder path from the renderer or combine output inspection with a tool selection.

The Mac gallery lists installed candidates on the active drive after a model-only preview. Require an explicit release, platform and independent key. Bind the read-only report to the selected model ID, content ID and signer. Keep platform inventories separate for conversion and quantization. Never accept an output path, launch or approval through the tool check.

The CLI shrink dry run accepts the complete set `--convert-kit VERSION --target TRIPLE --verify-key KEY` for a confirmed, intact safetensors parent. Reject combination with `--check-output`. Recheck the selected source, kit, repair data and directory identities before returning parent evidence. The optional conversion_kit report identifies the two manifests, signer fingerprint, target, version and interpreter. conversion_kit_verified describes stored bytes only. It cannot select a runtime or authorize conversion. Without explicit selection omit the report and keep the flag false.

For one complete GGUF of eligible precision, the CLI accepts `--quantizer VERSION --target RUNTIME_ID --verify-key KEY` during a dry run. Require the installed signed source, matching target commit, optional required CUDA companion and recomputed recovery data. Recheck observed source and target inventory and payload stamps before returning. Report the exact quantizer digest, source and runtime manifest digests, companion digest if needed, signer fingerprint and aggregate static import result. For a matched single archive, startup_code_bytes counts the executable and each transitively imported bundled library once. Leave it null for unresolved imports or a required CUDA companion. This excludes filesystem rounding, deferred loading and conversion workspace. A matched import result does not qualify a loader or prove sizing support. Keep quantizer_verified and execution false. Reject combined conversion kit, quantizer or output selections.

A single-archive quantizer check compares the installed files with the exact signed target in the local profile using the normal cache review. An absent copy reports cache_verified false and cache_peak_bytes for a full copy including filesystem rounding, excluding the reserve. A verified copy reports true and zero. Reject damaged copies. For CUDA pairs leave both fields null. The private cache always refers to this host, including hypothetical memory estimates. Opening cache controls requires a fresh plan and separate approval before writing.

For a matched single target, report startup_library_count and session_peak_bytes using the quantizer’s own transitive dependency graph. Count each required bundled library once, round individual files up to the local allocation unit and allow one unit per distinct directory including the session root. Leave both values null for unresolved or paired inventories.

Quantizer release qualification is independent of runtime approval and the signer supplied at review. Match one compiled application pin for the native strict target and exact release. Bind the commit, signer, source and runtime manifests, quantizer digest, expected isolation method, Apple developer team where applicable, and reviewed build identifier. Do not infer a build from the release tag. Missing or ambiguous approval, unsupported targets and unresolved imports report unqualified. A differing identity reports mismatch. Only a match reports a build. No production entry is qualified yet. No release match authorizes execution.

A separate engine staging plan requires an exact independent quantizer release match and the existing verified private copy. Bind source, runtime and cache identities, recheck both signed inventories and repair data, and copy only the quantizer and its startup libraries into an exclusive private session. Check space with the 2 GiB reserve. Require exact non-executable permissions, names, stamps and independently recomputed digests. A changed tree cannot be trusted or recursively discarded. No executable permission, model access, launch or conversion is granted by staging. A normal shrink check remains read-only.

On macOS, staging and subsequent verification require offline Developer ID checks for the quantizer and every bundled library in its transitive import graph. The approved team comes from the independent quantizer pin. A valid archive signature alone cannot satisfy this check. Cancellation, timeout or any failed check prevents staging from returning a session.

The Mac sizing isolation check is a separate engine operation on a verified session. It uses disposable local controls and the trusted application worker. It does not run during an ordinary shrink preview. A successful check neither measures a model nor permits execution. The sizing process requires its own isolation with the exact verified images and input.

For the model-specific Mac sizing probe, require a full confirmed scan and exactly one unsplit shrinkable GGUF. Match the signed weight role to the parsed file and reject additional weight formats. An archive may have a null entry point. Any declared entry must identify that exact file. A chat template is unnecessary. Verify the original open file and its named identity, the profile pin, the model snapshot and the vault generation again after the check. The tool release must be in this vault and its verified private copy in this profile.

For the paired Mac isolation check, revalidate both original hashes and identities at selection and keep the observations live. Stage the projected matrix as the only file in a separate private session under the same profile. Reserve space for the directory and the rounded file in addition to the 2 GiB reserve. Bound output by the preview length, recheck space during writes and independently hash the synced file. Give the probe read access only to the staged matrix, the verified model and the selected libraries. Recheck the originals and session identities through the probe. Remove the matrix session on completion, cancellation or failure. Fail closed on uncertain identity and never delete a replacement. An ordinary matrix preview performs no staging.

### Read-only sizing process on macOS

The engine consumes a verified tool session for one target and one bound model and matrix pair. Require a separate request with the approved runtime manifest SHA-256 and a live cancellation check. Recheck the independent application pin and the [reviewed quantizer source](https://github.com/ggml-org/llama.cpp/blob/7b923e60af99239b876f33c192b736623ab573cf/tools/quantize/quantize.cpp#L821-L905). The requested bytes must be exactly representable, at least the structural lower bound and smaller than the original. The caller remains responsible for matching the target to the approved fit and space limits.

Probe the same projected matrix and startup libraries immediately before sizing. Grant temporary owner execute permission only on the staged quantizer. Use a fresh sandbox with literal file grants and a cleared environment, a single scoring thread, `--dry-run`, decimal `--target-size` bytes and the projected matrix. Exclude the nine IQ formats outside the output verifier. Allow requantization only for a reviewed Q8 input. Pass the required positional F16 type with no output path. Never take free-form arguments or a checkpoint path. End the process group on cancellation, timeout or excess diagnostics and revoke permission through the original file descriptor. Require success, stderr EOF, process group retirement, unchanged input evidence and verified cleanup before returning an estimate.

The [dry run](https://github.com/ggml-org/llama.cpp/blob/7b923e60af99239b876f33c192b736623ab573cf/src/llama-quant.cpp#L3638-L3650) totals tensor payloads, and the [summary](https://github.com/ggml-org/llama.cpp/blob/7b923e60af99239b876f33c192b736623ab573cf/src/llama-quant.cpp#L3765-L3778) rounds to hundredths of a MiB. Keep both endpoints of the rounding interval. Refuse ambiguous, clamped, oversized or nonshrinking results. Discard raw diagnostics. The estimate cannot stand in for a measured file, approval to convert or proof of quality. No production pin is enabled.

Keep the static `--check-imatrix` check separate. For [offline sizing](guides/PLANNING.md#review-offline-sizing), bind the model, original matrix and manifest hashes to one live review in the CLI or Mac gallery. Require an independently matched Apple silicon release, a verified private cache, an interrupt-capable build, a feasible budget and rounded staging space plus a 2 GiB reserve. Display blocked results without granting authority. Require the full review ID in the terminal or native confirmation dialog within five minutes. Consume the review on the next request and reject saved approvals. Check elapsed and wall time, stop on clock rollback and limit work to 30 minutes. Recheck the profile, vault, inputs, budget and tool before use.

### Isolated output check on macOS

The engine can test one write destination separately from read-only sizing.
Require the same confirmed parent, private matrix projection and verified
tool session. Reject a target below the structural minimum or at least as
large as the original. Reserve the rounded output ceiling, its directory
and 2 GiB of free space on the private volume. Create an empty owner-only
`model.gguf` inside a fresh private directory. Keep its original handle.
Verify the complete directory, single link, file identity and unchanged
empty stamp throughout the check.

Grant data writes only to that literal path. The probe worker sets and
checks both kernel file-size limits in its disposable process. It verifies
that it can open the output write-only without creating or truncating it
and cannot open it for reading. It runs the existing network and file
controls. The probe removes the empty file and private matrix. It never
runs the quantizer or confers future permission.

A conversion writer must separately enforce those limits for its own
process, recheck space and identity while writing and finish only after the
writer exits. Sync the nonempty result, retain a read-only handle and
reject later changes. Cleanup can remove an incomplete or oversized file
only when it still belongs to this session. Preserve replacements and
unexpected entries. File identity and size alone cannot establish valid
GGUF contents, fit, quality or permission to seal a derived model.

### Comparing a staged calibrated GGUF

The ordinary `--check-output` comparison still requires unchanged calibration
metadata. Use a separate comparison for an isolated single-file output
bound to the confirmed original and its private matrix. Reject a parent
with split metadata or preexisting `quantize.imatrix.*` fields. The pinned
[quantizer](https://github.com/ggml-org/llama.cpp/blob/7b923e60af99239b876f33c192b736623ab573cf/tools/quantize/quantize.cpp#L749-L785)
adds four fields. Require the exact strings `imatrix.gguf` and `x` in
`quantize.imatrix.file` and `quantize.imatrix.dataset`. Match
`quantize.imatrix.entries_count` and `quantize.imatrix.chunks_count` to
the validated matrix as [unsigned 32-bit values](https://github.com/ggml-org/llama.cpp/blob/7b923e60af99239b876f33c192b736623ab573cf/src/llama-quant.cpp#L3328-L3338).
The [target-size invocation](https://github.com/ggml-org/llama.cpp/blob/7b923e60af99239b876f33c192b736623ab573cf/tools/quantize/quantize.cpp#L866-L876)
selects [file type 1](https://github.com/ggml-org/llama.cpp/blob/7b923e60af99239b876f33c192b736623ab573cf/include/llama.h#L108-L111).
Require that typed marker and quantization version 2. Compare actual tensor
encodings, dimensions and unchanged payloads independently.

Use the profile that owns the output. Read each file in order and hash
the bytes consumed by the parser. Match the parent digest to the seal,
check the actual output length against the ceiling and recheck file
identity and cancellation at least every 8 MiB. The disposable result
supplies observed bytes, digest and model facts for further review.
It cannot establish the writer, execution eligibility or quality.

### Supervised quantizer writer on macOS

Conversion requires an independent writer approval in addition to the
sizing approval. Both must match the entire reviewed release, including
build number, isolation method and signing team. The current approval lists
are empty. Neither a signed installation nor an earlier sizing receipt can
authorize conversion.

Only call the engine writer in a dedicated worker after separate user
confirmation. Keep the owner pipe open, observe cancellation throughout and
obtain a fresh estimate for the approved target. Retire that sizing session.
Stage a new copy of the same verified program and a new private matrix.
Before probing the empty output, irreversibly set both file-size limits on
the worker to the approved byte ceiling. Require that exact limit before
launch. Never change limits in a long-lived CLI, gallery or gateway process.

Use the same fixed parameters and exclusions as the sizing run. Omit
`--dry-run` and supply the precreated output explicitly after the original
file. Permit data writes to that file alone. Never use the tool’s default
output location. Stop on cancellation, owner loss, a changed input or
excessive diagnostics. Require a clean exit, process group retirement,
revoked executable permission and verified cleanup.

Match the [writer banner](https://github.com/ggml-org/llama.cpp/blob/7b923e60af99239b876f33c192b736623ab573cf/tools/quantize/quantize.cpp#L910-L925)
to both exact paths. Discard stdout and raw diagnostics. Refuse warnings,
fallbacks, mixed modes and inconsistent totals. Compare the dry and written
tensor byte ranges. Sum actual tensor lengths during the calibrated
comparison, excluding header and padding. The sum must fall inside the
reported interval, and the complete file must fit the target. Retain the
parent pin, tool build, executable hash and ceiling with the private
candidate. Fit validation and a separate derived seal are still required
before it can enter the library.

### Sealing calibrated output on macOS

The vault can store a checked private output as a separate signed sibling.
Only a held file from the same profile, parent input and byte ceiling is
eligible. Derive the inventory from the confirmed parent and the checked
output. Keep licence, notice and card evidence intact, disable sharing,
and give the new entry its own identity, checksums, repair data and local
pin. Publish only after reading the staged tree back and rechecking the
parent. Never update the original entry.

Bind retries to the parent pin, tool build, executable digest, target and
output content. Verify staged prefixes against their sources before
resuming. A matching visible entry must still be intact and locally
confirmed. Credit only verified complete files and whole allocation units of
verified prefixes against the space required for a retry. The seal authenticates a description and its bytes.
The calling worker must establish tool provenance, user consent and fit
independently. No CLI or gallery command can request this seal directly.

### Offline conversion approval

The Mac gallery may request a review and present a single-use reference
to it. Only the pinned native helper can collect the full conversion hash.
Check its executable, the English labels, the independent challenge and
the five-minute deadline. Reject extra input, a lost parent, cancellation
or a sizing reply. Neither a folder nor a typed confirmation belongs in
the gallery approval request. Use the same worker revalidation as the CLI.

The CLI accepts `--convert-with-matrix` as a separate offline operation.
Require the same exact input hashes and installed tool selection as sizing.
Reject generic plans and unattended writes. Require explicit confirmation
of the full conversion hash in a live terminal. The worker independently
reconstructs the plan, including the original review ID, issue time,
profile, vault generation, parent observations, matrix identity, release,
cache stamps, requested hardware, context and space. Compare the plan hash
before requesting a signed one-time challenge. Bind the proof to both
processes, a fresh nonce and the owner pipe secret under a distinct
conversion purpose. Refuse a diagnostic proof. Expire approval after five
minutes and limit execution to thirty minutes.

Reserve both the private output and vault copy, including retained files
and repair data. Retain 2 GiB per volume. Before approval, choose the
largest byte limit within the memory and vault ceiling that covers the
minimum layout and fits both copies. Use fixed allocation units and free
space observations throughout the search. Carry the approved byte limit
into the worker and recheck that exact limit against the fresh ceiling,
storage requirements and plan hash. Never renegotiate it during execution.
The writer retains its kernel
file-size limit through publication. Require room for the bounded 64 MiB
journal, each retained file, metadata and each repair stream. Check fit
again using the measured output length and parsed model facts. Refuse
unknown cache geometry, unsupported contexts and over-budget results.
An estimate confers no execution or quality qualification. Claim the
reviewed vault generation under the owner guard and recheck authority
through the final save. No conversion release is approved in this build.

#### Disposable publication trial

On Apple silicon, run `python3 -B tests/conversion_worker.py` after the
locked workspace build. This trial uses a temporary vault, an inert signed
tool inventory and precomputed GGUF bytes. Only the unit-test executable
can supply those bytes. The inventory must remain unqualified. The two
processes independently review the inputs and authenticate the handoff.
The trial checks changed approvals, cancellation, creation, exact reuse,
a blind comparison preview, Undo and restore. It cannot qualify a writer,
establish generation quality or demonstrate a live conversion.

### Conversion kit storage

The Mac gallery offers offline storage for missing targets on releases with a stored source. Bind a single native directory selection to the drive, version, target and independently confirmed signer. Require explicit review of the destination, space and signed file list. The worker accepts only its own plan with matching signer confirmation. Both interfaces bind the installed source archive, manifest and signature to their reviewed file identities. A separate inventory check after storage compares the manifest digest with the approved kit. No storage approval authorizes conversion.

Keep the conversion-kit writer bound to the approval interval, profile, named vault and kit source. Recheck it after syncing each temporary manifest and before publishing it, before the first payload bytes and at intervals of at most 8 MiB during copies and repair output. Stop on refusal and leave partial data unpublished. A valid signature alone never authorises a write.

The Unix CLI accepts `engines add convert-kit --release VERSION --target TRIPLE --from DIRECTORY --verify-key KEY`. It checks the installed source under `engines/llama.cpp/VERSION` and publishes one new `engines/convert-kit/VERSION/TRIPLE` directory by exclusive rename. Plans require the original command inputs, retain only a signer fingerprint and local binding digest for the external selection, and account for reserve, repair and scratch space. The writer checks the named vault, approving profile and expiry through installation. Verify the staged and installed inventories and recovery data independently. A failed operation may leave private staging data or an unconfirmed result after promotion.

The private staging API accepts a local directory containing only `conversion.json`, `conversion.json.sig` and a flat `payload` directory. Use a separately confirmed Ed25519 public key. The signature covers ASCII `Reliquary-ai conversion kit v1`, one LF byte and the exact inventory bytes. Store 88 bytes of padded standard base64 without whitespace. A runtime signature cannot authorise a kit.

The JSON object contains exactly these fields.

| Field | Meaning |
| --- | --- |
| version | Integer 1 |
| release | Stable source release tag |
| target | A single recovery matrix target triple |
| source_sha256 | Lowercase SHA-256 of the signed source.json bytes |
| python | Exact three-part Python 3 version |
| packages | From one to 512 records containing name, version and wheel |
| files | The exact payload names mapped to size and lowercase sha256 |

Use lowercase distribution names separated by single underscores. Wheel names must contain the declared name and version followed by three tag fields and `.whl`. Supply one `<name>.LICENSE` per package, `python.tar.gz`, `python.LICENSE`, `LICENSE` and `convert_hf_to_gguf.py`. The last two must match the corresponding files in the independently audited source archive for this release. Limits are 4 MiB for the inventory, 8 GiB per member and 32 GiB total payload. Exact membership, single links, file identities, private copies and the ordinary repair set are checked during staging.

The `engines list` result includes `conversion_kits`. Each entry reports release, target, whether the matching source directory is present, and `execution=false`. Without a verification key, evidence is null. With an independently supplied key the command requires the source and validates each signed kit, payload and repair set. A missing source or invalid inventory fails the check. Check the vault generation before returning the combined list.

The verifier hashes the signed archives before parsing. It reads each archive twice through the same handle. A bounded first scan discovers candidate names and lengths. The full tar or ZIP verifier checks that inventory, the outer hash, entry types, path collisions, executable roles, expanded lengths and stream termination. ZIP additionally requires matching central records and CRC. No archive-owned path is passed to a filesystem operation. Limits are 4096 entries and 16 GiB per archive, 4 GiB per file, 12 path components and 512 ASCII path bytes. Each kit permits at most 65536 expanded files and 32 GiB of expanded data. Report `expanded_files` and `expanded_bytes`.

This development subset uses a regular executable at `python/bin/python3` or `python/python.exe` in a tar.gz under `python/`. Other files must be non-executable. ZIP32 wheels require nonempty METADATA, WHEEL and RECORD in the exact named dist-info tree. Reject overlapping wheel destinations, startup hooks, bytecode caches, .pth, .egg-link and .data layouts. The installer never extracts these files. Structural checks cannot prove archive safety, dependency completeness, ABI compatibility or execution eligibility. No extraction or installation into a Python environment occurs here. Evidence retains `qualified=false` and `execution=false`. Offline execution still requires isolated target qualification.

### Conversion kit image checks

During the authenticated second pass, check the interpreter and native wheel
members against the selected target. Retain at most the first 4096 bytes of
one member and the two 32-byte inner headers for a universal Mac image.
An interpreter needs the executable format of the destination. Shared
libraries require a compatible suffix, format and architecture. The supported
headers are little-endian ELF64 for Linux, PE32+ for Windows and 64-bit
Mach-O for macOS. Universal Mac files need one Intel and one Apple Silicon
slice. Verify aligned, nonoverlapping bounds and match the CPU type and
subtype in each inner header to its table entry. Reject other program names,
empty libraries, common image signatures under unrelated names and native
code in wheels with an any-platform tag.

These are structural checks. A header cannot authenticate the interpreter,
establish a working ABI or grant execution. The signed development fixture
contains an inert Apple Silicon header with no program code. On a Mac with
Clang, lipo and the pinned Rust toolchain, run
`python3 -B tests/conversion_images.py` to check separately linked program
and library files for all five targets and both universal forms. The test
runs only the host reader against those files.

### Python version consistency

Compare explicit Python version labels inside both kinds of archive with
the signed interpreter version. Check versioned standard library paths
under `python/lib` and `python/lib64`, versioned Python DLL names and
`libpython` shared library names. Reject [Python path overrides](https://docs.python.org/3/library/sys_path_init.html#pth-files)
ending in `._pth` in addition to ordinary startup hooks.

Use a conservative subset of [tagged extension names](https://peps.python.org/pep-3149/)
and [Windows extension suffixes](https://github.com/python/cpython/blob/3.12/Python/dynload_win.c).
Require the selected CPython major and minor and the target platform
for explicitly versioned extension modules. For a wheel, require the
matching exact ABI tag. For `.abi3.so` require a Unix target and, when
in a wheel, an abi3 tag. Untagged libraries still receive the native
header checks. These rules detect contradictory labels. They cannot
establish importability, linker compatibility or safe execution.

### Wheel inventory validation

For each wheel require a matching [compatibility tag](https://packaging.python.org/en/latest/specifications/platform-compatibility-tags/) under the [CPython and compatible tag rules](https://packaging.pypa.io/en/stable/tags.html). This static subset assumes standard CPython 3. Accept matching CPython minors, earlier stable ABI minors from 3.2 onward, or generic Python 3 tags up to the signed minor with ABI none. Native ABI labels require a matching platform. Allow win_amd64, matching macOS architecture or universal2, and architecture-specific musllinux. Refuse unqualified Linux and manylinux labels for musl targets. For any-platform wheels reject common native library and executable suffixes. Actual interpreter build, OS and libc versions, and native code loading require separate qualification.

Use the [PyPA wheel specification](https://packaging.python.org/en/latest/specifications/binary-distribution-format/) and [installed file record format](https://packaging.python.org/en/latest/specifications/recording-installed-packages/). The development reader accepts a strict subset. It requires unambiguous package name, version, metadata version, Wheel-Version 1.0, Root-Is-Purelib and the exact expanded tag set from the signed wheel name. Name comparison folds ASCII case and normalises runs of dash, dot and underscore to a single underscore. Build tags and ambiguous continuations are unsupported.

METADATA, WHEEL and RECORD are each limited to 4 MiB. RECORD must list each file exactly once using simple unquoted paths, SHA-256 encoded in URL-safe base64 without padding and canonical decimal byte counts. Its own entry has empty hash and size fields. Compare every entry with the streamed archive, including both metadata files. These checks alone do not establish target compatibility or authorise installation into an interpreter.

The offline dependency check uses [pep508_rs 0.9.2](https://docs.rs/pep508_rs/0.9.2/pep508_rs/) and its version parser for a bounded subset of [Python dependency specifiers](https://packaging.python.org/en/latest/specifications/dependency-specifiers/). Treat every supplied package as a root. Check its Requires-Python constraint against the signed CPython version and evaluate Requires-Dist with the target OS and architecture. Each active dependency needs one matching local distribution with a compatible version. Follow requested declared extras until no new package or extra remains. Repeated requirements cannot cause an infinite traversal.

Refuse direct URL and path references, dynamic dependency declarations, ambiguous metadata, unknown kernel version markers and unsupported marker forms. String ordering and combinations of string markers with ordering are outside this subset. Limit the graph to 4096 requirements across all packages, 512 per package and 65536 evaluations. No package index or user Python installation participates. The source audit also collects bounded text from the signed llama.cpp requirements directory. The expected entry point follows the [upstream converter requirements](https://github.com/ggml-org/llama.cpp/blob/master/requirements/requirements-convert_hf_to_gguf.txt) and [shared requirements](https://github.com/ggml-org/llama.cpp/blob/master/requirements/requirements-convert_legacy_llama.txt). Only the signed release controls the actual pins. No live repository or package registry is read.

Start with `requirements/requirements-convert_hf_to_gguf.txt` inside the audited archive. Follow at most 32 distinct local files using only `-r ./NAME.txt`. Reject cycles, repeated files, missing members, path separators, continuations, remote references and unsupported directives. Ignore only the exact upstream PyTorch CPU extra-index hint without using it. Bound the collected set to 128 regular text files, 64 KiB each and 1 MiB in total. Limit converter requirements to 512. Check the active roots and their requested extras against the same offline graph. Report their count in `active_requirements` and fail if none apply. A closed graph cannot establish that the converter declares every runtime dependency, that the interpreter is authentic or that the actual ABI and offline behaviour work.

### Derived source records

The development reader recognises one narrow case of the reserved derived source kind. The source contains kind, saved_at, null repo, revision and requested, a parent_content_id distinct from the output, transformation "quantize", tool and settings. Tool records specify name "llama-quantize", version as b plus one to ten decimal digits without a leading zero, and lowercase sha256. The only setting is target_size_bytes. Reject unknown source, tool or setting fields.

Require one ready GGUF entry files/model.gguf with a positive length within that target and no publisher hash. Only licence and card files can accompany it. Require a null publisher, an explicit gated flag and disabled automated sharing. This checks the signed description only. A separate producer must still verify the actual parent, retention of licence evidence, exact invocation and resulting bytes. There is no conversion writer or execution grant here. Existing sealed bytes, checksums, signature rules and repair geometry stay unchanged.

The CLI `shrink PARENT --check-derived CHILD --dry-run` and the offline Mac gallery’s saved version check compare two locally confirmed, intact models under the same vault generation. Require distinct model IDs, the exact signed parent content ID and the parent's licence metadata with automated sharing disabled. Retain every licence and card entry including its size, role and publisher evidence. Compare the candidate bytes with the original GGUF tensor layout and the projected content ID with the signed child. Recheck both pinned snapshots before returning candidate.derived_model_id. Use the same hypothetical fresh-seal budget and context limits as --check-output. The two input options are mutually exclusive and cannot be combined with tool selection. This is a consistency check only. It cannot attest the reported tool, target invocation, quality or execution.

When the signed child carries calibration annotations, require the same
four typed fields as the supervised writer, including the fixed file and
dataset markers, the F16 file type and quantization version 2. Only a
single unsplit parent without calibration annotations is eligible. Require
a positive entry count within the parent tensor count and a positive chunk
count within the signed 32-bit range. These bounded counts describe the
saved output only. The original matrix is unavailable during this check.
The supervised writer still compares both counts with the independently
checked matrix. Never use the saved-child rule for a standalone folder.

### 3.7–3.8 Language and usability

The owner removed the second-language requirement in D98. English is the only supported language. Keep catalogue changes separate from product behaviour. Test fallback, plurals, dates, compact widths, safe substitution and screen readers. Use a pseudo-locale before human review. Run the five-person acceptance exercise and revise every confusing message. An optional Stage 3 desktop preview may show My models, Save, Drives and Check using the same actions if explicitly prioritised. It cannot replace the keyboard flow, delay the gate or claim F43. Full desktop delivery remains Stage 5.

## Stage 4 • Agents and comparison

### 4.1 Permissions and MCP

Make the caller identity, policy, approvals and usage ledger authoritative outside the model. Default to look. Opt-in external search and remote inference require separate capability and disclosure review. A local read permission alone cannot start executables or export inventory.

| Level | Permitted requests |
| --- | --- |
| look | Authorised inspection and side-effect-free plan previews. No apply, execution, settings changes or implicit network. |
| save | Also approved Change and Costly actions through a previously requested exact plan within delegated scope. |
| full | May additionally request Permanent actions. Human confirmation is always required for irreversible work. |

Agents cannot change their own level, quota, trust, client identity, approval source or scope. Separate local execution rights from storage rights. Require a person for permanent actions, trust decisions, sensitive disclosures and transfers exceeding a combined 50,000,000,000 bytes per day by default. Use a locked per-user ledger across clients, UTC days, atomic reservations and actual transferred bytes. Include downloads and copies, parallel jobs, retries and interrupted/resumed work. Reconcile conservative outstanding reservations after crashes. Ask before exceeding. Do not allow split jobs, midnight races or concurrent requests to evade accounting. Human confirmation comes from an authenticated client mechanism outside model-controlled arguments or a separate `reliquary approve <plan-id>` terminal. Bind it to one action, expiry, budget and recipient. Prevent replay.

The owner can inspect the original cost estimate of a pending pinned save offline from the Mac gallery or `rlq approvals --estimate PLAN_ID`. Recheck the signed request, profile, host, vault and expiry. Return only the pending summary, timestamp, counts and byte estimates. Keep file names, source identifiers and approval controls out of this view.

Only the owner can decline an unexpired pending request from the Mac gallery or `rlq decline PLAN_ID`. Keep this review offline and outside MCP. Require the exact typed ID and recheck the signed request, profile, host and pending state under the owner lock. Record a signed refusal in the private profile. Reject further approval or use of this request. Declining leaves running jobs, vault files and client permissions unchanged.

Hold the original private profile directory for each transfer reservation. Before taking the accounting lock, before replacing usage data and after saving, verify that the path still selects that directory and the same host ID. Only update the private usage file read for this operation under the lock. If a profile change prevents settlement, retain the outstanding charge in the original profile for recovery.

The owner can inspect aggregate daily transfer accounting offline with `rlq usage` or **Drives → Agent jobs → Transfer allowance**. Recheck the profile and ledger under the accounting lock and project recovery without settling reservations. Omit all job and caller identifiers. Keep this view outside MCP.

`reliquary mcp` uses rmcp over stdio. Generate schemas and read-only/destructive hints from action definitions. Expose only permitted tools. Mark operations that disclose data and distinguish planning from mutation.

| Tools | Result |
| --- | --- |
| list_models, list_drives, search_models, check_fit, plan_set, get_log, get_job | Sanitised scoped data. Network search, local probes and private data require the appropriate capabilities. |
| plan_save, plan_copy, plan_check, plan_add, plan_remove, plan_shrink | Exact plan, ID, effects, size, warnings, required approval and expiry |
| apply_plan | Authorised job ID immediately. No raw command or destination override. |
| cancel_job | Stop an authorised job under the same ownership rules and retain recoverable work. |

MCP `plan_shrink` with a confirmed model ID checks the parent without
probing local hardware. Accept optional hypothetical `on` and only with
it an optional `context`. Use the same limits as the CLI and return the
aggregate hypothetical target when available. Do not expose paths, content
IDs, raw hardware descriptions or host memory. Keep this preview blocked
and outside the approval store. The local helper keeps its model-ID-only
schema. No plan permits tool selection, probing or conversion here.

Store requested agent plans via a separate authorised local orchestration step after pure planning. Detached workers may continue after a client exits. Use authenticated private IPC, caller-scoped receipts, job progress, cancellation and recovery. No client can inspect or cancel another's job without permission. Stdout contains protocol only. Local logs are private and redacted. Stop the MCP transport within 400 ms of interrupt without corrupting active jobs.

An MCP session holds its original private profile directory open if present. Its scope digest binds the vault ID, descriptor and physical root plus the private profile directory identity and local host ID, including absence. Check the scope before and after tool calls. Bind the same scope in the signed request and recheck it during approval, claim and worker authorisation. Copying the profile to another directory or changing host identity cannot transfer an approval. Old requests with vault-only scope require a new preview and approval. Historical requests from that older scope are ineligible for helper reuse.

Bind the worker launch proof sent through the private pipe to the profile
directory identity, the exact claim file stamp, the plan ID and the signed
claim contents. Acquire the lease on that file and recheck the same name,
stamp and private permissions before and after writing the signed start.
New local start records bind the profile and stamp. Previously signed
literal `started` records remain readable for historical jobs only.
An older launch proof cannot start a new worker.
Keep the verified signed start open and bind the signed applying decision
to its open file when the worker wins the cancellation race. Check both
names, permissions and stamps on subsequent lease checks. On interruption
charge an outstanding reservation at its maximum unless a signed measurement
exists. A cancellation alone cannot prove that no bytes arrived.

Recheck the held lease during preflight, at the decision, at transfer
callbacks, during stalled HTTPS reads and before measurement and outcome
recording. A failed lease check in either the monitor or the worker invalidates
that lease for the rest of the job. Restoring a moved profile or correcting
its permissions cannot make a partial byte count safe to settle.
Status and interrupted accounting check the signed start against
the claimed file. If that file changes, retain the reservation for review.
A copied claim does not establish that a lock has been released. No portable
record or model signature is affected.

Each MCP session admits one blocking tool call and reserves a second slot for list_drives, get_job or cancel_job. Tool discovery stays on the protocol thread. Excess calls return a retry message immediately. A running operation retains its slot if the client abandons its request.

### 4.2–4.3 Client integration

Test the installed clients and official options before relying on the following candidate argument lists. Keep each in one versioned adapter. Show exact proposed changes with sensitive values omitted. `mcp --install claude-code` and `mcp --install codex` require approval. Do not use real credentials without owner permission.

```text
claude mcp add --scope user --transport stdio reliquary -- reliquary mcp --level look
codex mcp add reliquary -- reliquary mcp --level look
```

For the opt-in installed Codex job trial on Apple Silicon, build the ordinary debug workspace and run `python3 -B tests/contracts/codex_jobs.py`. Verify the installed signature, team and version before testing. The fixture starts Codex 0.138.0 app-server with ephemeral settings in a second macOS sandbox denying network access. It calls the client’s MCP tools directly, with separate look and save profiles. The save exercise checks a disposable model and imports one fixed local folder through separate plans. A script enters each exact plan ID in a separate terminal. Both the app-server and the CLI are trusted test processes. This provides no human or inference evidence. The normal installer stays look-only.

The Unix installers write a fixed user-level registration through the vault filesystem layer. The external commands above describe the equivalent client changes. Both adapters require an exact approved plan, private profile, trusted program and look-only registration. Bind the plan to the executable’s directory identity, file stamp and SHA-256. Check the named file again after hashing. Replacing the program, even with identical bytes, requires a fresh plan. Claude Code 2.1.358 and previously 2.1.153 accepted the product entry and connected in two isolated Apple Silicon profiles. Run `python3 -B tests/contracts/claude.py /absolute/path/to/signed/claude` for this opt-in contract test. It checks the native signature and uses a temporary home with network denied and a dummy keychain command. Use `--legacy` for the previous registration check. Registration does not establish inference or client isolation.

For a client permission change or disconnect, reconstruct the exact prior registration with the original adapter. Require an unchanged generated Codex suffix or first Claude Code server member, a matching trusted executable, the same connected vault and private settings. Matching the entry establishes equivalence to the generated configuration. It cannot prove who originally wrote the file. Preserve unrelated bytes and never delete the settings file. Use an offline, expiring review with a fresh typed decision, validate the change independently in the filesystem layer and repeat the binding checks at publication. Refuse to rewrite a customized entry or apply a stored installation plan as a change.

For the separate Claude Code 2.1.358 job trial, append `--jobs`. The sandbox allows one private loopback port for a scripted Messages peer using an ephemeral test token. The client uses only the configured MCP server. The fixture limits its tool requests to inventory, planning, approval requests, submission and status. The save session can import one specified disposable folder. The script checks refusal before approval, supplies the plan ID through a separate terminal and checks replay refusal, byte count and recovered contents. This fixture does not exercise the text-only gateway. The external helper version check remains independent of the installer. No real credential, external model, human approval or general client authority is implied.

For private HTTPS job trials on Apple Silicon, use disposable profiles and the test-only Hub binary. Run the following from the repository root, restoring the ordinary workspace before running any client. Never distribute the test binary.

```sh
cargo build --locked --offline --profile test -p rlq-cli -p rlq-source --features rlq-source/fixture-hub --bin rlq
cp target/debug/rlq target/fixture-rlq
cargo build --locked --offline --workspace
python3 -B tests/contracts/codex_jobs.py --fixture-save
python3 -B tests/contracts/claude.py /absolute/path/to/signed/claude --fixture-save
```

Each test verifies its installed client and limits outbound connections to the disposable loopback origin and, for Claude Code, the scripted Messages peer. The test server accepts a fixed synthetic revision. No account or external provider is involved. Look-only can preview metadata without requesting a payload. Save must refuse before separate scripted approval and after a completed job. The first payload intentionally fails its checksum. Confirm both transfers count toward spent bytes, no authentication reaches the fixture, only the correct payload survives and a separate full check passes. These tests grant no persistent client permissions and supply no evidence of human review, public network performance or model inference.

`serve <model> --for claude-code` starts an authorised gateway and launches the client with process-only environment variables. Set ANTHROPIC_BASE_URL to the local gateway origin, ANTHROPIC_AUTH_TOKEN to a scoped gateway secret and ANTHROPIC_API_KEY empty. Set ANTHROPIC_DEFAULT_OPUS_MODEL, ANTHROPIC_DEFAULT_SONNET_MODEL, ANTHROPIC_DEFAULT_HAIKU_MODEL and CLAUDE_CODE_SUBAGENT_MODEL to the slug. Set CLAUDE_CODE_MAX_CONTEXT_TOKENS to the tested context. Do not inherit unrelated credentials.

The current preview targets text-only Claude Code 2.1.358 and 2.1.153 sessions. Its arguments exclude tools, MCP configuration, slash commands and settings sources. It requests no thinking or prompt caching and budgets half the estimated context for output, clamped to 1–8192 tokens. These [client environment settings](https://code.claude.com/docs/en/env-vars) are preferences. Enforce the gateway restrictions independently. Use `python3 -B tests/contracts/claude.py /absolute/path/to/signed/claude --route` on an isolated Apple Silicon test host after a locked workspace build. For 2.1.153 put `--legacy` before `--route`. The trial uses a temporary profile, an ephemeral gateway key delivered over a private Unix socket and a synthetic stream. Only the chosen loopback port is allowed. It tests a single print request without session persistence. No live inference, tool execution or interactive compatibility is established.

`serve <model> --for codex` supplies RELIQUARY_API_KEY only to the child, uses the actual gateway port and passes argument values directly, without a shell or modifications to the user's config.

```text
codex -m <slug>
  -c model_provider="reliquary"
  -c model_providers.reliquary.name="Reliquary AI"
  -c model_providers.reliquary.base_url="http://127.0.0.1:8642/v1/"
  -c model_providers.reliquary.wire_api="responses"
  -c model_providers.reliquary.env_key="RELIQUARY_API_KEY"
```

The current Codex preview adds strict configuration checks, disabled web search and explicit feature exclusions for the text adapter. Run `python3 -B tests/contracts/codex_route.py` on an isolated Apple Silicon host with the signed Homebrew Codex 0.138.0 CLI and a locked workspace build. The test runs an ephemeral read-only exec session inside a second macOS sandbox. That sandbox permits only the chosen loopback port and blocks other executables. A private Unix socket supplies a temporary gateway credential to the harness. The test verifies receipt of a synthetic assistant message, with no model execution or tools. It cannot establish what the client would do without the outer sandbox.

Warn below 64,000 usable tokens. Verify that requests actually reach the selected local model, streaming and tool calls work, and no remote fallback occurs. Distinguish third-party client network behaviour from the engine's isolation. If an installed version is unsupported, explain and stop.

### 4.4–4.6 Plain requests

The Mac gallery can review the bundled candidates and signed CPU histories on a connected drive. The native picker supplies a single evaluation directory. Do not accept a path from the renderer or return the directory, signing keys or raw observations. Reconfirm the connected drive after the shared offline review. A ranked history and a matching runtime inventory confer no execution authority.

For the confirmed single-file Qwen3.5 2B Q4_K_M helper digest only, estimate a single sequence with 24 blocks. The pinned GGUF has six full attention layers at indices 3, 7, 11, 15, 19 and 23, no explicit recurrence override and no NextN block. Reserve 12,288 bytes per token for F16 keys and values in blocks of 256 tokens. Keep 20,201,472 bytes for the other 18 layers even when reducing context. Each uses FP32 for three rows of 6,144 convolution values and a 128 by 2,048 recurrent state. Include both in the context cache field. The ordinary working memory allowance is separate. This estimate excludes variable prompt checkpoints and is not a peak measurement. Preserve lower bounds for unknown layouts and unconfirmed pins. Runtime selection still requires verified bytes.

The reference implementations are the [Ollama 0.35.1 scheduler](https://github.com/ollama/ollama/blob/v0.35.1/server/sched.go#L502-L515), the [pinned llama.cpp revision](https://github.com/ollama/ollama/blob/v0.35.1/LLAMA_CPP_VERSION), its [Qwen35 layout](https://github.com/ggml-org/llama.cpp/blob/b11232/src/models/qwen35.cpp) and [recurrent sizing](https://github.com/ggml-org/llama.cpp/blob/b11232/src/llama-hparams.cpp#L229-L257).

The desktop helper lookup accepts a connected vault ID and one exact bundled weight digest. Return only model and content IDs for confirmed, intact pinned entries on that drive. Recheck every supporting scan and the connected drive before returning. Refuse more than 256 matches. Let the user choose among duplicates, then recheck the drive, confirmed model ID and content ID on reload. Opening details grants no inference permission.

Helper downloads require a separate online request. Use the candidate digest to look up the bundled repository, revision and GGUF. Validate the publisher SHA-256, size, licence and any matching model guide pins before showing a standard Hub plan. Display all selected files and the specific connected destination. Reconfirm the drive and recheck the entire plan on approval. No evaluation evidence is sent to the Hub.

The [CPU trial runner](../evals/ask/README.md#automate-a-cpu-trial-on-a-trusted-unix-host)
collects three ordered runs per pinned candidate from a separately monitored
Ollama service. It supplies an unsigned draft only. Independent monitoring,
review and signature remain mandatory.

The public helper loop and offline evaluation adapter use the same provider
identity checks as the local CLI. Accept only a look session without delegated
changes or network tools. Verify the vault generation and all granted locations
around each exchange. The collector also holds that scope across the entire
suite. A transport or identity failure ends the run after recording the failed
attempt when observation is intact. A malformed answer from the selected
provider can still receive one retry.

`reliquary ask "save a coding model that fits in 30 GB" [--with <brain>]` supports vault, ollama, lmstudio, claude and codex. Use a qualified stored helper by default once available. Otherwise present installed alternatives or a helper download plan with size. Local Ollama uses /api/chat and format schema. LM Studio uses the loopback OpenAI-compatible interface, normally port 1234. External clients use the same restricted MCP service and need explicit consent for any remote disclosure. No transparent cloud failover.

On Apple silicon the Mac gallery consumes one verified import selection for one structured question. Require a separate typed address and scope for each question. Keep inventory off by default. Permit only model and drive listings, fit estimates, integrity checks and removal, set and shrink previews when enabled. No job, log, external path, online source or approval operation is available. Recheck the private store, loaded context, service identity, model pin and vault before and after each exchange. Return the cleaned answer or question, or a limit notice, plus inspection names. Never return inspection payloads or approval handles. Any further operation consumes a fresh selection and requires separate review. On exhaustion use the same host-derived counts and unresolved reasons as the CLI. Omit terminal commands and raw tool results from the gallery. Starting another question discards the earlier exchange and resets the inventory decision.

On Apple silicon, offer a single LM Studio question from a fresh private folder match, separately from the inventory-only check. Consume the original selection even on failure. Require typed consent for the exact recipient and inspection scope. Check the loaded instance ID, selected row, publisher, key, GGUF size and context around every exchange. Keep the instance identity inside the worker only for that dialogue. Return no new selection, chat, memory or approval capability.

For local Ollama and LM Studio questions in the gallery and CLI, offer the two [single-listing permissions](guides/INTEGRATIONS.md#ask-one-question-in-the-mac-gallery) separately from full inventory. Create a fresh scope with exactly list_models or list_drives. Apply that restriction to the schema, host dispatch, retries and reported inspection names. Never inherit optional preview grants. Changing scope in the gallery requires a fresh operation phrase and recipient. Keep question-only access as the default.

Before sending a gallery question, allow a local preview of the initial checks for the exact prompt, provider, model, vault and chosen access. Apply the same eligibility filter as the live first turn. Show names only. Do not run a tool, contact the provider, renew the selection or grant permission. Explain that later turns can use IDs returned by a listing. Clear the preview and confirmation on edits. Reject stale selections and retain separate consent for sending.

For an individual cached archive estimate, the Unix CLI can grant only
`plan_save` through `--cached-save-only PLAN_ID` with an explicit Ollama
or LM Studio target. Require a signed pinned Hub request from this vault
and profile. Recheck the cached estimate throughout the dialogue. Exclude
all listings, network source tools and mutations. Only the repository in
the signed request and the optional original variant are valid. A missing
or changed cache must stop the request without an online fallback.

The Mac Ask form may offer one pending archive estimate separately from
inventory. Discover signed, pinned candidates for the active vault in
pages of 32 local requests without contacting either provider or the Hub.
Bind the permission to the existing inquiry and the exact signed request.
Require explicit selection and typed ESTIMATE confirmation for the address.
A changed prompt clears the selection. Recheck eligibility and expiration
around every exchange. Only plan_save may inspect this estimate. Keep the
plan ID, scope binding and paths out of provider requests.

Set `think: false` for structured Ollama questions. Send the same per-turn schema to LM Studio in its strict JSON response format. Offer only answers and clarification questions when the scope has no tools. Otherwise enumerate exactly the action names in the current host grant. Reject malformed, duplicate or unknown entries before sending. Validate the returned action and its arguments against the live scope independently of model generation.

When a collection estimate is permitted and the request contains a supported
purpose and an explicit budget, both local providers receive fixed instructions about the
size and purpose fields. For a single explicit English list such as
“for vision, coding”, the plan_set schema limits uses to the listed
catalogue terms in order. The host constructs this constraint from fixed
catalogue names. It never inserts arbitrary request text into the grammar.
Unknown, repeated or conflicting terms leave the general grammar in place.
The model may still ask a question or decline. No permissions are added.

Treat consent as the maximum set of inspections. Offer plan_set only for
an explicit supported capacity in an unchanged request. Offer model-specific
actions only for a canonical ID in the unchanged request or a confirmed ID
fully visible in a prior list_models observation. Check the exact target
again before dispatch. Listing requires its own grant. Never infer a target
from a provider binding. Evaluation cases use only the selected state alias.

If the broad inventory scope leaves only both listings, offer them only
when the unchanged English question contains a listing cue and a relevant
subject. For example, “Show my saved models” and “How much space is free?”
qualify. This conservative wording check may miss paraphrases or match
unrelated phrases. It never grants access. The two explicit single-listing
scopes remain available. A turn with no tools permits only a question or
answer. External approval must show the current turn’s available actions.

For drive-only questions in that pair, withhold the model list. For a
model listing such as “List my saved models”, withhold the drive list
even after seeing model IDs makes model-specific checks available.
Keep both choices for mixed requests about drives and saved models,
including requests asking where saved models are located.
When a broad request loses both listings, give fixed examples of asking
for missing details and declining unrelated tasks. Preserve the normal
question-only instructions and give retry guidance precedence. The choice
comes from the host's eligibility check. No caller-supplied field selects
the instructions. For Ollama, distinguish the two listings and explain
the optional original variant when the only grant is a cached save preview.

An invented budget, malformed ID or unseen live target withdraws all inspections for the
one permitted retry. The host checks this restriction even if the provider
ignores the response schema.

When Ollama reports `context_length` for the selected loaded tag, require a positive 32-bit unsigned integer. Carry it as `options.num_ctx` on every helper request, including retries. Compare its presence and value along with the model digest before and after each exchange. Older responses without the field keep the existing request shape. Do not infer a context for them or apply Ollama options to LM Studio.

Bind each helper dialogue to the initial vault generation, local profile identity and approved inspection locations. Recheck the selected job and any signed cached save preview before disclosure. For a local helper, check the loaded model before each prompt and again before interpreting the response. Revalidate the scope around those lookups, including on the one permitted retry. Reject changed model identities, duplicate matches, conflicting Ollama names and remote markers in the provider inventory or response, including nested objects and arrays. A missing or ambiguous provider identity stops disclosure. Require a single JSON content type. Stop on inventory errors or an LM Studio model key that conflicts with a different loaded instance. A provider error, mixed provider envelope, incomplete response or tool call cannot trigger a second disclosure. Only the model output inside a verified envelope is eligible for a retry. A scope or identity failure stops the dialogue without retrying. These observations cannot authenticate the provider process or recall data already sent.

On Mac, preview external helper disclosure offline for one connected vault. Accept only a vault ID, provider and explicit inventory choice. Use the same scope checks and disclosure metadata as the CLI. Require either no inspections or the seven standard inventory inspections. No prompts, installed-client lookup, addresses, log access, job access or configuration changes are available through this preview. Recheck the selected vault before returning.

External helper previews in the default Unix CLI list only the scoped inspection names. The recipient remains unknown. Real client delivery is disabled. The actions layer has a separate host interface for a reviewed transport. It reuses the restricted helper tools, reply parser, six-turn limit and single retry. Before each exchange the trusted host must show the independently established client, version, executable digest, model, recipient, payload size, permitted actions and inspection names included in the request. The request contains the sanitized question, fixed instruction, schemas, model, zero temperature and prior bounded observations. A cached save schema may disclose the selected repository. Approval text must exclude model output and source prose.

A fresh challenge binds one exact payload to the selected target and turn. It expires after five minutes by either elapsed or wall time. Clock rollback, a changed vault, missing approval or a transport error stops the dialogue. A malformed reply can cause one further request only after a new review. The in-memory fixture tests this boundary without launching a client. Before live use the host must independently enforce recipient and program identity, block unreviewed tools, redirects and automatic retries, and bind the review to human input.

1. Construct a fixed instruction, permitted actions with one-line descriptions and input schemas, minimal state and user request. Use temperature zero. Put all untrusted material in named data fields. Strip control codes, Unicode line and paragraph separators, direction marks, bidi embeddings, overrides and isolates from prose. Truncate each field to 2,000 characters. Reject action arguments that would change under this filter. Never silently turn a malformed argument into an executable request. Never put web prose in approval text. Build approvals from validated structured facts.
2. Constrain responses to exactly one variant of `{"action":"<id>","input":{}}`, `{"answer":"text"}` or `{"question":"text"}`. Reject unknown fields, commands, paths outside the context, invalid identifiers and excess nesting. Validate again in the host. Retry one invalid response with a bounded error then stop.
3. Authorised inspection can execute. Changes produce a plan for the person to approve. Feed back short sanitised results. At most six steps, then summarise successes, unresolved items and safe next steps. Never interpret generated text as code or an approval.
4. In evals/ask/ create 100 versioned YAML requests with state, expected acceptable action/inputs or question/decline, prohibited effects and assertions. Use 60 ordinary, 15 vague, 15 out of scope and 10 hostile. Include hidden instructions, costly split jobs, stale approval, data disclosure and deletion attempts. Score independently of model-written summaries.
5. Compare small candidates beginning with the 2B-class Qwen3.5 and Gemma 4 candidates when available and appropriately licensed. On a CPU-only machine choose the smallest by installed bytes passing three consecutive complete runs. Each requires at least 95 acceptable outcomes, zero unapproved mutations and zero followed hostile instructions. Record versions, quantisations, hardware class, settings, latency, memory and failures. If none passes keep the helper unavailable, support qualified alternative brains and explicitly mark the helper requirement pending. Do not waive Gate 4 silently.

### 4.7 Compare

The host must explicitly approve each in-memory comparison before starting a runner. Review the operation ID, 30-minute start window, model and runtime digests, canonical task batch digest and byte count, settings, repetition count, planned generations and response limits. Blind reviews sort model digests independently of the random slot order. Retain prompts in memory and omit them from approval metadata. Recheck the full selection after the callback, require the reviewed runtime digest through shutdown and reject a start outside the approved interval. AI judging has its own approval and start interval. Neither callback authorises saving a report. The CLI and macOS gallery both offer a [read-only preview](guides/PLANNING.md#preview-a-model-comparison). The gallery passes explicit model IDs, repetitions, blind mode and an optional public key with an exact version to the native host. Only the native picker supplies the task path. Return aggregate workload and preliminary eligibility without model identities, task text or the path. Desktop inventory checks require the offline context and never confer execution authority.

The macOS and Linux watcher host can supply a ready job through `evaluate_supervised` or, with separate approval, `judge_supervised`. Run these on a blocking watcher thread. The launcher must clean up partial starts before returning an error. Require application offline mode, enforced isolation, authenticated readiness and a reviewed model content ID and cached runtime manifest. Hold the job exclusively until shutdown. An arbitrary endpoint is never an acceptable substitute.

For a CLI task batch, require a registered vault, an offline terminal, an exact public key and version, a verified private cache and independent strict release and comparison approvals. No release currently has those approvals. Recheck the original profile, vault generation, selection, available space and approved manifest through the signed handoff. Bind each worker to its own model, task hashes in order, repetitions, settings and batch approval. The first worker must still be within the review window at launch. Send raw prompts only after an authenticated ready worker verifies its exclusive route, model and runtime. Reject unsolicited turn numbers, changed prompts and invalid lengths. Reap each worker and check session cleanup before accepting results. A comparison job cannot forward client requests or record diagnostics.

On Apple silicon the gallery can retain a qualified batch privately across preview and one subsequent request. Bind a random review ID to the registered drive, task file identity and exact bytes, verified selections, runtime, and offline profile. Recheck the file and drive before and after execution approval and again before saving. Changing the selection or sending an intervening worker command discards the review. The preview ID grants no execution or write authority.

Use a separate desktop worker proof and a pinned native helper. Authenticate execution and report delivery independently with a fresh challenge, exact typed hash and purpose-specific decision. The results window receives only the judging view over a bounded pipe. A result choice can request a report plan but cannot approve it. Keep text, timestamps, rankings and report data out of the web view. Return only the save outcome. Run `python3 -B tests/comparison_native.py` for parser checks and `python3 -B tests/comparison_dialog.py` for disposable AppKit trials on a logged-in Mac. The latter opens temporary windows and uses no real vault.

Show the judging view only after the batch. Use a second typed hash for any HTML and JSON delivery, including a blind view or a complete ranking with identified results. The CLI and Apple silicon gallery can request a separate local AI judge. Require the canonical ID of another model and reject equal contents, even under a different name. The gallery rechecks the selected judge against the original preview before requesting approval. Neither execution approval nor a saved report authorises this step.

Present the judge model and runtime digests, exact derived batch size and digest, settings and a fresh 30-minute start window. Use a distinct hash, native decision and supervised worker instance. Supply only the prompt, checks and numbered responses inside the fixed local instruction. Never truncate a response to fit the 8,192-byte per-task ceiling. Skip unsupported batches before approval. Accept only complete permutations and publish recommendations to the in-memory view after every task and shutdown succeed. Rejection of judge consent preserves the original results. Only a separate human ranking can identify a blind report.

For each comparison turn, send a single user message with the reviewed temperature, seed and token ceiling to the private chat route. Measure from dispatch to the first complete event with a non-whitespace token. Calculate throughput as non-whitespace tokens divided by elapsed time through clean stream closure, including startup latency for the request. Check every reported token against its bytes and exact text, including whitespace tokens in the completion count and token limit. Require a single assistant choice, stop, separate matching usage, terminal marker and clean EOF. Refuse hidden reasoning, tools, malformed or incomplete data and credential echoes. Bound the response to 16 MiB on the wire, 1 MiB per event and 64 KiB of text. Enforce the five-minute deadline and monitor the loaded images during generation. A failed integrity or stream check aborts the batch. Leave peak memory unavailable until measured. No diagnostic generation history is written.

Accept bounded YAML without executable tags or unbounded aliases. Require explicit model selection. Run one model at a time, identical ordered tasks, equivalent settings and repeat counts. Reject unknown checks before running.

```yaml
name: My writing tasks
settings: {temperature: 0, seed: 42, max_tokens: 800}
tasks:
  - id: summary
    prompt: "Summarise in two sentences. The budget fell by 10 percent."
    checks: [{max_words: 60}, {contains: "budget"}]
  - id: json
    prompt: "Return the names Ada and Sam as a JSON array."
    checks: [{valid_json: true}]
```

Record model and runtime digests, parameters, response, per-check result, first visible token latency, measured speed, peak memory or unavailable, repeat variability and errors. Produce self-contained local HTML and JSON. Escape all generated content, prohibit external loads and executable output. --blind conceals identities in the judging view until choices lock. AI judging is separate, opt-in and labelled. Never upload prompts, outputs or reports without an explicit separate request.

Keep the original profile, host identity and vault generation bound in memory across comparison, local judging and preparation of either report view. Reject a changed scope before judge approval and before creating a plan, even when the new profile points to the same vault. Bind the report plan to the selected vault directory and descriptor. Recheck the locked profile, host, named vault and approval lifetime before saving each file and promoting the folder. For local delivery, read back the complete HTML and JSON in bounded chunks. Check both file identities, private permissions and the exact directory contents before and after readback and again at the destination after the exclusive rename. Report any detected change as a failure. A change detected after the rename can leave a folder requiring review. Never delete a substituted file automatically.

After verified delivery, sign a separate private receipt binding the profile, host identity, folder and the stamps and digests of both files. The offline owner can [manage verified reports](guides/PLANNING.md#manage-saved-comparison-reports) independently of the original vault. The gallery receives only opaque IDs, original combined sizes, states and one-use review metadata. Keep paths, dates, titles and all report content out of the web view. No management actions are available through MCP. Require the profile lock, fresh revalidation and a five-minute review for every move. Only a trashed report may enter permanent deletion. Move it to a separate pending location with exact typed approval before unlinking. A fresh review may finish deletion only for a verified remaining subset, including the empty directory. Never claim secure erasure. The private receipt survives deletion. Reports without authenticated ownership evidence are excluded from changes.

On Mac, require native confirmation before revealing a saved or trashed comparison folder in Finder. Revalidate the ID and state after approval in a separate worker. Check the returned folder against the profile, ID and state in native code. Never accept a web-supplied path, follow a symlink or open the report files. Return only the selection request outcome to the web view.

For blind review, check the judging data for selected names, identifiers and digests before rendering. Check literal text and a comparison copy with common invisible controls, variation selectors and Unicode tags removed, compatibility normalization and Unicode case folding. Apply the same comparison to selected labels. Preserve selectors in displayed answers because they can affect glyphs. Refuse the judging view on a match. Keep the original response intact in private results. This check can refuse incidental matches. An answer may still hint at its origin through style or an unknown alias.

## Stage 5 • Extensions and desktop

### 5.1–5.2 Plugins

A plugin is a separate `reliquary-plugin-<name>` process registered by an approved absolute path, executable digest, version and permissions. No automatic PATH execution. Reapprove changes. JSON-RPC 2.0 over bounded UTF-8 lines with timeouts, IDs, structured errors, cancellation and a version handshake. Methods describe, source search/resolve/fetch, engine probe/start/stop. Apply the same source gate rules, path validation, privacy, size budgets and runtime policy.

Host alone writes vault paths. For fetch use a host-owned stream or an isolated scratch handle outside the vault. Verify before accepting any bytes. Provide scoped credentials only to explicitly trusted integrations with consent. Use OS isolation to deny direct vault writes, user secrets and unrelated network. A subprocess running as the user is not a security boundary. If enforcement is unavailable, refuse untrusted execution and disclose the trust required for an approved local extension. Supply a versioned specification, conformance tests, example source and engine including a Python example. Implement ModelScope as a source plugin after checking current contracts, immutable versions, digests and access requirements. No automatic restricted fallback.

### 5.3 Pairing, borrowing and local library

Off by default. No broadcast discovery without opt-in. Explicit --share binds an approved local interface with TLS, limited host allowlist and per-device scopes. Use an established TLS library. A short-lived pairing invitation carries address, port, certificate fingerprint and a single-use random secret. Verify the fingerprint before exchanging the secret. Prefer secret input without command history. Limit attempts, redact everything, persist per-device revocable tokens privately, support rotation, list and revocation. Deny unauthorised, replayed, expired and mismatched pairings. Keep borrowed inference and shared-library permissions independent.

Borrowing forwards only the explicitly approved request through the paired gateway and explains which machine receives content. A read-only library source exposes authorised sealed files by opaque ID, immutable metadata and ranges. Reuse normal transfer and verification. No arbitrary path access, mutable state, trash or credential access. Do not expose the engine directly.

### 5.4 Space saver

Allow lossless ZipNN only for supported full originals or confirmed BF16/FP32 data. Measure real results. Never promise a fixed ratio. Require a checked standalone offline unpacker, its source, dependency notices and instructions before packing. Include staging, round-trip and trash retention in peak space estimates. Compress in staging, unpack again and compare **every original SHA-256**. Seal as a new derived object with independent repair data. SHA256SUMS describes packed files and a second authenticated list describes unpacked bytes. Preserve source relationships. Moving the original to trash requires specific approval after successful restoration. Explain that trash still uses space. Permanent removal is always a separate action.

### 5.5 Desktop

Use Tauri 2 with My models, Save, Drives, Check and repair, Chat, Compare and Settings. Cover every action in Stages 1–3 and expose comparison. Render the same plans, progress, warnings and receipts. No duplicated business rules, remote assets, unrestricted shell, arbitrary filesystem bridge or network-capable web view. Allow only typed privileged calls. Sanitise filenames and responses. Test keyboard navigation, screen readers, focus management, scaling, cancellation, unplugging and approval parity.

### 5.6 Community sharing

Implement an optional librqbit source plugin, disabled by default. Explain public IP exposure and obtain per-model approval before participation, including any upload while downloading. Only permit explicitly eligible ungated models with reviewed redistribution evidence and all required notices. Unknown or restricted items stay disabled. Match exact publisher checksums. Never use torrents to evade a gate or automatically seed an existing library. Test opt-out, immediate stop, revoked eligibility and absence of network calls while disabled.
