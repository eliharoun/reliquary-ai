# Decision log

Implementation baseline in specification 1.1, 24 December 2026. These are design choices. They carry no claim of release approval or measured results.

| ID | Decision | Why and consequence |
| --- | --- | --- |
| D01 | Display Reliquary-ai. Keep package and repository reliquary-ai, commands reliquary and rlq, identifiers and paths stable. | The owner renamed the product. Scripts keep short commands. Registry availability still needs checking. |
| D02 | First release stays Stage 1 with 16 public feature IDs. Incorporate the review as acceptance conditions. | The most important differentiator is an observable offline recovery. No extra roadmap phase. |
| D03 | Approve a specific typed plan, independently constrain networking, disclosure, execution and permanent effects. | A read label cannot let an agent run a program. Direct inspection and pure planning remain side-effect-free. |
| D04 | Separate completed transfer, authentic identity, publisher match, component completeness, physical protection and capability proof. | A saved model can be intact but lack its runner or projector. |
| D05 | Preserve the rlq-rs-1 layout, file checksums and both vectors. Stream indexes. Preflight every window before repair. | The last window can fail after earlier windows look recoverable. Large indexes can exceed the memory budget. |
| D06 | Reconstruct from multiple independently damaged copies into separate healthy storage. Retain original signed evidence. | Matching good blocks can supplement local recovery capacity. Never alter donors. |
| D07 | Add signature redundancy, optional off-drive evidence, model-scoped acceptance receipts and a standalone recovery kit before first release. | A rewritten drive cannot authenticate its own history. Third-party signature trust must never silently spread across a vault. |
| D08 | Give fsx separate durability protocols for locks, journals, staging, repair, metadata and promotion. Use random host IDs on shared media. | Replacing a live lock or rewriting full model files would violate safety. Computer names are private. |
| D09 | Resume only verified durable parts of the same representation. Independently hash incoming material even without publisher checksums. | A moving link, weak validator or damaged staging file must never become a trusted baseline. |
| D10 | Drive identity confidence and verified copy health take precedence over folder count. Add opt-in local discovery, priorities and incremental backup. | A cloned folder cannot justify deleting the last known healthy copy. |
| D11 | Offer an optional narrow usability preview in Stage 3. Keep full desktop in Stage 5. | Earlier user testing is valuable without displacing offline recovery and execution. |
| D12 | Require independent executable trust, scoped platform proof and measured isolation. | A generated reply, a blocked TCP call and a verified offline drill are different evidence. |
| D13 | Add explicit trash empty, exact plan replay and recovery subcommands under existing actions. | Provide necessary ways to finish workflows and avoid approval drift. |
| D14 | Keep auxiliary client and release details as version-tested adapter inputs. | External behaviour changes. A check-first item is pending until evidence is recorded. |

Append one row per material implementation choice with date, task, decision, alternatives considered, impact, evidence and any owner approval reference. Keep previous entries. Document a superseding decision instead of rewriting history.
