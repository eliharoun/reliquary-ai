# Reliquary-ai · Cover gallery

Design handoff · 28 December 2026 · repository reference cf1611d · design only

**Approved design B** uses the paper cover gallery and compact controls in both modes. The light theme is Slate Blue & Chalk. The dark theme is Slate Blue & Graphite. Following the system appearance by default is a design recommendation. All models, dates, drive IDs, sizes and results in these mockups are illustrative. No real collection was opened.

[Dark gallery](dark.png) · [Light gallery](light.png) · [Dark actions](dark-sheets.png) · [Light actions](light-sheets.png) · [Controls](controls.png) · [Asset index and Figma layers](ASSETS.md) · [Tokens](tokens.json) · [Contrast results](contrast.csv)

![Dark cover gallery](dark.png)

![Light cover gallery](light.png)

## Start here in a new session

Follow [the repository instructions](../../AGENTS.md) and [reading order](../../README.md#reading-order). Recheck [current status](../STATUS.md) and [task order](../BUILD.md) before implementation. The reference revision above dates the design review. Use [the current action schema](../schema/actions.json) and [interface contract](../INTERFACES.md) for behaviour. Source paths below are relative to the repository root.

Approval covers the visual design. The [optional preservation preview](../EXTENSIONS.md) still needs explicit prioritisation. Start with a disposable read-only inventory fixture and the first verification case below when authorised. Keep Stage 5 and release gates separate.

## What the user should see first

Cedar was checked recently. Losing Travel could still mean losing Cedar. The single warning line connects that consequence to **Make a backup**. The user can review a destination without opening Cedar first. A visible Save action opens the folder picker directly. Keep complexity in the plan and file details where it helps a decision.

| Decision | Reason and trade-off |
| --- | --- |
| Four paper covers in an open grid | The user chose recognition by artwork. A table would fit more rows. Keep search, sorting and exact ID lookup for large collections. Art never signals condition. |
| Three navigation destinations | My models, Drives and Check and repair cover the preservation preview. Save is an action. Keep engineering controls, chat and comparison out of the preview. |
| Short notice above the covers | The original two-drive illustration and large banner took space from the collection. Use the theme’s reminder background, thin amber glyph, consequence and a text action. Show the highest-priority issue first and provide a count and link to the rest when present. Never rotate warnings automatically. |
| Low-profile controls | Reserve the only filled button for the current primary action. Use a fine search baseline, thin active underline, small trailing arrows, visible overflow dots and an inline progress track. No floating action button or badges competing with the artwork. |
| Compact sheets | Keep the model thumbnail, destination and consequences together. Reuse the same sheet for planning, progress and receipt. Navigation back restores the initiating tile and scroll position. |
| Separate check evidence | File integrity, backup independence, origin and ability to run answer different questions. Never merge them into a green health score. |

## Approved colour roles

Use these opaque sRGB values from [tokens.json](tokens.json). Both themes use the same component hierarchy, art and spacing. Switch colours by role.

| Theme key and use | Light | Dark |
| --- | --- | --- |
| canvas · page | #F8F9FC | #171A21 |
| surface · sheets and menus | #FFFFFF | #202632 |
| action · primary fill, links, active tab, focus, filled progress | #22445B | #87AEFF |
| onAction · text and glyph on a filled button | #FFFFFF | #0E1B31 |
| reminder · slim backup notice | #E9F1F5 | #22445B |
| selection · selected menu row and progress track | #DCEAF2 | #22445B |
| warning · caution icon or supporting text | #754805 | #FFD482 |
| hover · primary fill | #2C566F | #A4C2FF |
| pressed · primary fill | #183346 | #729EFF |

The selected slate blue is #22445B, equivalent to rgba(34, 68, 91, 1). It carries actions in light mode and highlights surfaces in dark mode. Keep the dark sheet surface graphite. Preserve the bright cobalt action colour in dark mode. Its contrast against the slate reminder is 4.66:1, so keep the inline link at full opacity. Pair the amber icon with the actual consequence and a next action. Use the reminder token for the backup strip even though its content is a warning.

Button label contrast measures 10.26:1 in light mode and 7.81:1 in dark mode. The hover and pressed fills are implementation values for the compact buttons. Keep the focus ring visible and underline inline actions on hover. Selected rows retain a checkmark. The two modes share 32 px button faces and 44 px targets.

## Geometry and interaction

At 1440 × 820 the 1320 px content area starts at x 60. The 76 px header contains the wordmark, centred navigation and current drive with free space and appearance menu. Active navigation has a 2 px underline and stronger text. Page heading starts 36 px below the header in a 68 px row. The 218 px search and Save action sit at its right. Leave 24 px before the notice. Minimum notice height is 54 px with 16 px side padding. Let long copy wrap and grow. Hide the notice and its gap when there is no finding.

At reference width, covers start at y 348. Use four 312 × 208 images with 24 px gutters and 12 px corners. Leave the surrounding tile unboxed. A 48 px name row includes the always-visible More button. Below it show decimal size, historical check date and one backup action or caveat. Place the offline policy and date explanation after the grid, outside the scroll path of controls. The offline label reflects the policy for external traffic. A disconnected drive gets its own label.

| Available width | Columns | Adaptation |
| --- | --- | --- |
| 1180 px and above | 4 | Cap content at 1320 px. Use 32–60 px gutters. |
| 840–1179 px | 3 | 24 px gutters, 20 px gaps. Shorten drive chrome, preserving its full accessible name. |
| 560–839 px | 2 | 20 px gutters and 16 px gaps. Move navigation below the brand and search onto the next row. |
| Below 560 px | 1 | 16 px gutters. Stack notice text and action. Wrap tools. Use a full-width sheet with scrolling body. |

Use effective width under zoom. No drive details, status text or approval terms may disappear. At high zoom, prefer a stacked label and value to clipping. Let names wrap. Resolve duplicates with exact IDs and drive identity before any write. A visible short ID in the examples is a fixture alias. Always expose the complete trusted ID and exact location at review.

![Appearance, keyboard, menus and progress](controls.png)

- **Action** — 32 px face, 9 px radius, 12 px side padding, 8 px gap, 16 px leading glyph. Centre inside a non-overlapping 44 px minimum hit target. All icon buttons have 44 × 44 targets. Menu highlights may be 42 px inside a 44 px row. Increase the sheet’s visual 35 px fact rows to at least 44 px wherever selectable.
- **Focus** — 2 px action-colour outline with a 4 px gap. Keep visible above artwork using an opaque canvas gap. Never remove native forced-colour focus. Hover underlines text actions. Press changes the fill without scaling or moving the target. Disabled controls give a reason in readable text. Pending actions reject duplicate activation.
- **Keyboard** — standard landmarks, one H1, list semantics, heading links and sibling buttons. Tab follows visual order. Enter opens a model or activates the focused action. Space activates buttons. Cmd/Ctrl+F focuses local search. Escape first closes a popup, then a sheet, or clears a focused search. Trap focus only in a modal. Return it to the trigger. Menu buttons announce expanded state, arrows move through options, Escape restores focus. A focused sheet begins at its heading. No automatic submit on opening or selecting a destination.
- **Appearance** — the sun or moon indicates the active appearance. The accessible label includes current mode. Offer Use system setting, Light and Dark as a radio group. Apply immediately without losing selection, search or approval context. Follow OS changes only in system mode. Keep overrides session-local pending an approved preference action. No browser storage or vault write.
- **Motion** — 100 ms for colour and underline, 160 ms for a sheet to fade in with up to 6 px travel. No cover zoom, repeating animations or hover-only controls. Respect reduced motion immediately.
- **Search and order** — filter locally by safe name or exact ID. Keep active drive visible. Show result count and Clear search on no matches. Default needs first, then priority from actions. The boards show the optional Last checked ordering. Retain warnings when filtering. Allow Name, Size and Last checked, with missing dates last and a stable ID tie-break.
- **Details** — show a single 440 px sheet, 24 px padding, 16 px sections, max height viewport minus 32 px. Never stack dialogs. Expanded Files and space lists selected paths, byte sizes, verification, exclusions, costs and available technical facts. Preserve the primary decision and allow scrolling to all details. Cancel is always available before approval.

## Implementation map

![Review, detail, copy, verification and damage](dark-sheets.png)

Use the matching [light sheets](light-sheets.png). Each panel shows an independent state. A receipt follows a successful operation. A backup report requires its own explicit verification. No background scan or surprise follow-up write.

| User intent | Behaviour and action boundary |
| --- | --- |
| First visit | Ask where to keep models, then whether to save. Offer existing and new locations, free space and Finish for now. Never auto-select a suggested USB drive. Preview and approve creation or registration separately via vault.create or vault.register. No account, download or whole-drive scan. |
| Open My models | Resolve through select_vault, connected_vaults and confirmation of the displayed registration. Use Context::list, protection, historical_checks and unfinished through rlq-actions. Group by content_id. Represent remembered disconnected data with last-seen dates. Empty collection offers Save a model. Loading, unavailable, permission denied and no search matches are distinct from empty. |
| Save local folder | Save a model → native folder selection → review → Save to [drive]. Use Input::Add with folder kind. Allow renaming inline. Selection is never approval. Show exact source, destination, planned bytes, free space, repair overhead where known, licence, creator, uploader, completeness, missing files and risks. Distinguish storage from fit and measured offline use. Mark unknown facts plainly. Warn about personal files. A partial selection stays archive-only. |
| Open model | Open the cover or name to show file, backup, publisher and run facts. More offers Check files, Make a backup, View details. The ellipsis is optional for the first two tasks. Use Context::inspect for a full read-only check, equivalent to rlq check MODEL --no-repair. Quick metadata checks never imply a full pass. Surface the read cost before starting. |
| Drives | Show each registered label, ID, connection and current free space where verified. Do not display remembered space as live. Drive selection changes the view only. Missing default, ambiguous identity or invalid descriptor requires explicit resolution. No fallback to another target mid-operation. |
| Make a backup | Notice → choose a destination → review copy → Copy to [drive]. A selected radio row is shown in the mock. No default target. Keep the source visible and ineligible. Plan Input::Copy with the specific model. Render Create, Verified, Repair and Reconcile distinctly. Show skips, costs and shared storage warnings. A verified no-op needs no new copy claim. |
| Check both copies | From the receipt or Check Archive link, request verify_backup or verify_backups for the named registered drive IDs. Explain reads of both sides. Use backup_report, per-side states, verified_vaults, independent_copies and independence_confirmed. Show separate-drive confirmation only within that report. Valid files on shared or uncertain storage remain at risk. A remembered vault is a lead for inspection. |
| Check and repair | Start with a model selector or the preselected affected model. Read-only check is separate from Input::Check with approved repair. For damage show affected files and what stayed unchanged. Offer check backups or recovery onto a spare. Identify source, donor and empty target by label, ID and location. The existing CLI maps check --from ... --restore-to ... to Input::Copy with donors. Preview, approve and verify the recovered copy. Never overwrite the source by default. |
| No runtime | Show Runs here separately. Unknown, archive-only, too large and not tested are valid results. Preserve the ability to save. The scope excludes a chat launch or a claim of offline qualification. |

### Approval and progress

Read docs/SPEC.md first, then all README-linked project contracts before coding. Follow docs/STATUS.md and docs/BUILD.md. Stage gates 1–4 remain pending. This design targets only the optional, explicitly prioritised preview in docs/EXTENSIONS.md §3.7–3.8. It does not start Stage 5, replace the terminal or fulfil F43.

Front ends call only rlq-actions. Inspect crates/rlq-actions/src/contract.rs, local.rs, local/backup_check.rs and docs/schema/actions.json against the implementation revision. At cf1611d Context::apply explicitly rejects a caller other than cli. A desktop principal, trusted approval path and cancellation support must be designed and tested in actions before enabling these controls. Never impersonate the CLI, shell out, bypass policy, expose a general file bridge or invent unavailable data. Current native Windows writes remain unavailable. Respect metadata-only restrictions.

Carry the exact plan through review. Show place, effect, cost and risks before approval. Confirm required IDs, destination, local versus network effects, free and peak space and material warnings outside disclosures. Use backend budgets including the 2 GiB reserve. Show exact bytes in details, decimal GB in summaries. Unknown final size or a missing estimate must never be inferred from a thumbnail, file count or another plan. If required information is unavailable, block approval until actions supplies it. Keep plan, caller and expiry bound. On edits, expiry, changed drive or mismatched policy, request a fresh plan and a new explicit approval. Use one explicit click for ordinary saves. Reserve typed confirmation for actions that require it. Never retry automatically or delete in the background.

Show an inline work row with phase, model, destination and byte count. Bind by operation_id and increasing sequence. Use completed_bytes and total_bytes per phase. The thin line supplements text. When total is unknown, show only phase and completed bytes. No success at 100% until a verified terminal result. Show Stop only where supported, then Stopping until confirmed. Keep staging out of the gallery. On success show a durable receipt with model, drive and verified outcome. Offer the next relevant check without running it.

### Evidence and error copy

Use the action’s status. Show the most serious finding first and retain independent origin, priority, run and location details. Historical last_full is always dated. No optimistic write or check success.

| Evidence | Message intent and next action |
| --- | --- |
| unresolved_fault, changed, altered or incomplete_scan | Explain the recorded issue first. Keep any old pass explicitly historical. Offer read-only inspection, then a separate repair review. |
| unconfirmed or metadata-only | Explain that identity or files remain unconfirmed. Request independent evidence. Do not mark intact. |
| never_checked, stale, recent | Show Never checked, Check again, or a dated last full check. Only a current inspection can describe the files now. |
| Same volume, shared backing or unknown independence | Explain that one drive failure could affect both copies. Recommend another physical drive. Never infer separate drives from labels. |
| Too little space or busy | Show required and available space or the lock finding. Offer a different destination or a fresh review later. Do not force unlock or clean staging. |
| Interrupted or disconnected | Identify which operation stopped, any known changes and what is safe. Keep original and staging. Reconnect the same drive and review again. Do not claim that partial writes rolled back. |

All shipped sentences, accessibility labels, dates, counts and errors belong in locales/en. The boards are copy drafts. Reuse existing Fluent keys where the effect matches. Add gallery, appearance, review and progress keys with plural forms and isolated values. Use the message, safe, next and code supplied by actions. Expose safe command equivalents in details as text only. Escape hostile names, bidi controls, URLs and untrusted replies. No personal paths in portable records. No remote assets, telemetry or unsolicited network activity. Announce phase changes politely and errors once. Keep written recovery instructions available.

## Verification for the next session

1. Begin with a failing fixture test for a recent full check with no verified backup. Expect a date plus an actionable risk notice. Repeat for two checked copies on one disk and an offline remembered copy. None qualifies as independent.
2. Cover duplicate names and IDs, hostile labels, long paths, unknown file sizes, zero and 500 models, search, and cleared filters. Ensure no write or network request on open, cancel or theme change.
3. Exercise changed source, swapped device, expired plan, low space, interrupted transfer and repeated approval. No stale apply or duplicate operation. Use disposable fixtures only. Keep receipts, read-only results and repaired results distinct.
4. Check both modes at 1440, 1024, 768 and 360 effective pixels, 200% zoom, forced colours, reduced motion, keyboard-only and screen readers. Verify accessible names, logical return focus, non-overlapping targets and untruncated plans. Confirm mode parity and all local asset fallbacks.
5. Run the consented five-person exercise from docs/USABILITY.md before claiming intuitive use. Keep blocked runtime tasks pending. Follow AGENTS.md for repository checks, ledger and commit requirements in the authorised implementation task.

**Design verification only.** Editable Figma boards were inspected visually. [44 token checks](contrast.csv) cover normal text at 4.5:1 and selected control boundaries at 3:1. No app execution, OS qualification or human usability evidence is implied.
