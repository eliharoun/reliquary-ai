# Reliquary-ai

**Save an open-weight model today. Check it, repair it and run it offline years later.**

Implementation handoff · Specification 1.1 · 24 December 2026 · Apache-2.0

This is the design for a new product. It includes no built application. The first public release is the safe vault. Offline execution follows in Stage 2. The design covers all five stages and supersedes the December 23 research, build specification and design review for implementation. No prior conversation is needed.

## Starting a repository

Place this tree at the repository root. Keep the filenames and relative locations. If integrating into an existing repository, reconcile existing guidance and preserve unrelated work. Read AGENTS.md and the entire numbered reading list first. Give the coding agent the following instruction.

> Build Reliquary-ai under the supplied specification 1.1. Inspect the repository and read the entire handoff before editing. Start with the first unverified task in docs/BUILD.md, initially 1.1. Implement and test in order, commit locally per task and maintain docs/DECISIONS.md and docs/STATUS.md. Honour the owner-only boundaries. Never equate a local pass with cross-platform acceptance. Stop at any unmet stage gate with the evidence, blocker and exact next step. Do not implement later stages early. Do not publish.

## Reading order

1. [Agent operating rules](AGENTS.md)
2. [Product, architecture and engineering rules](docs/SPEC.md)
3. [Vault, identity, copies and transactions](docs/VAULT-FORMAT.md)
4. [Repair format, recovery procedure and vectors](docs/REPAIR.md) and [machine-readable vectors](docs/repair-vectors.json)
5. [Source resolution, transfer, formats and imports](docs/SOURCES.md)
6. [Actions, approval, terminal, menu and output](docs/INTERFACES.md)
7. [Stage 2 runtime and offline proof](docs/RUNTIME.md)
8. [Stages 3 to 5](docs/EXTENSIONS.md)
9. [Ordered work, feature ownership and stage gates](docs/BUILD.md)
10. [Test cases, security checks and release qualification](docs/ACCEPTANCE.md)
11. [External checks, packaging and release ownership](docs/RELEASE.md)
12. [Decision log](docs/DECISIONS.md) and [progress ledger](docs/STATUS.md)

## First complete user journey

A person chooses a drive, previews a local model or a download, approves the exact files and sees which parts have publisher evidence. They make a second checked copy. Months later, a check identifies damage, shows what can be saved and repairs it offline. Even if both drives have faults, matching good blocks may be enough to reconstruct a verified copy on a healthy drive. A person with only a file browser and a checksum program can still inspect and check the result.

After Stage 2 the person can also plug the drive into a supported, sufficiently powerful computer with empty caches, no installed model software and no network, and start a tested model. Report the platform and functions actually tested.

Replace the opening setup material with tested end-user instructions as the product ships. Keep the technical contract under docs/.
