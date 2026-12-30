# Manage vaults, models and collections

[Reliquary AI](../../README.md) · [CLI setup](CLI.md)

Use **Forget vault** to disconnect a drive, **Move to Trash** to keep a recoverable copy on that drive, or permanent deletion to remove reviewed files. Only the last option can free space. [Check a backup](BACKUPS.md) before removing anything.

- [Manage a library](#manage-a-library)
- [Review other copies before removing a model](#review-other-copies-before-removing-a-model)
- [Undo a change](#undo-a-change)
- [Permanent deletion](#permanent-deletion)

## Manage a library

In the [macOS gallery](../../desktop/README.md) choose **Drives → Manage**. Open a vault to rename it, change its default status or manage model trash. **Forget vault** disconnects the folder and preserves files. **Move to Trash** moves the entire folder on the same drive. Neither frees space. Clear the default first. Keep the original profile and drive for recovery.

| Action | CLI |
| --- | --- |
| Find vault IDs, paths and Trash status | `rlq vault list` |
| Set a local name | `rlq vault rename ID "Travel"` or `rlq rename MODEL_ID "Research"` |
| Remove a local name | Repeat the rename with `""` |
| Clear the default | `rlq --vault PATH settings set default-vault none` |
| Disconnect without moving files | `rlq vault forget ID` |
| Trash or restore a vault | `rlq vault trash ID` or `rlq vault restore ID` |
| Review permanent vault removal | `rlq vault purge ID --dry-run` |
| Trash or restore one model | `rlq remove MODEL_ID` or `rlq trash restore --model MODEL_ID` |
| Manage collections | `rlq library list`, `rlq library create NAME`, `rlq library rename NAME NEW`, `rlq library delete NAME` |
| Toggle favorite or membership | `rlq library favorite MODEL_ID` or `rlq library membership NAME MODEL_ID` |
| Save, change or remove a repository bookmark | `rlq save --later OWNER/MODEL`, `rlq library wish OWNER/MODEL NEW/MODEL`, `rlq library wish OWNER/MODEL` |

With multiple vaults, use `--vault PATH` for model and collection commands. Local model names follow content across copies. Signed names, IDs and paths stay unchanged. Use IDs for unambiguous CLI selection. Deleting a collection leaves its models in place.

**Permanent vault deletion** is available only after moving a vault to Trash. Review the entire file list, including recovery data and any other files. Check a separate backup first. Remove `--dry-run` and type the full vault ID when prompted. Scripts require `--yes --permanently --confirm-id ID`. An interrupted purge can require a fresh review of the remaining files. Restore never overwrites another folder. A changed folder, unsafe file, pending operation or changed drive identity may block deletion. Trash is local to this application, separate from the operating system’s trash.

## Review other copies before removing a model

Use `rlq remove MODEL --dry-run` to review the copies remembered on this
computer. Permanent removal and trash previews include the same history.
For each matching copy, look for the last sighting, last full check, any
recorded damage or interruption and a same-volume warning. Missing local
identity evidence leaves the copy unconfirmed. A remembered entry may be
offline. These previews never inspect the other drives or count remembered
copies as independent protection.

Verify the backup separately with `rlq list MODEL --verify-backup VAULT_ID`.
If the displayed history changes after a preview, review a new plan before
proceeding.

## Undo a change

In the macOS gallery, open the vault you changed and choose **Drives → Undo a change**. Check the vault and the proposed change before selecting **Undo this change**. For a model, check its original name, ID and size. Reviewing a large model can take time because Reliquary AI verifies its files.

The gallery and CLI share the same undo record. Preview it in the terminal with the same vault selected.

```sh
rlq undo --dry-run
rlq undo --yes
```

- Undoing an import moves the new vault entry to **Model Trash**. The source files stay in place. No space is freed. To bring it back, restore that specific entry from Model Trash. Reusing an existing archive creates no new undo record.
- Undo can restore a previous copy goal, backup priority, default vault, gateway port or chat history setting. If this would turn chat history back on, the gallery asks for fresh consent.
- When there is no saved change to reverse, Undo looks for the most recent eligible removal. To restore a different item, choose it directly in **Model Trash** or preview `rlq trash restore --model ID --dry-run`.

Always review a fresh proposal. Undo does not maintain a complete stack of earlier settings. It cannot reverse permanent deletion.

## Permanent deletion

Use ordinary `remove MODEL` to retain the ability to undo. To preview
permanent removal use `remove MODEL --now --dry-run`. Preview an exact trash
entry with `trash empty --model ID --dry-run`. Omitting the model selects all
catalogued trash on the selected vault. Review each ID, size and last check.
A historical copy may be stale or offline. Keep the approving profile and vault in place during removal, undo and cleanup. If either changes, inspect the current location of each model before approving a new plan.

Interactive deletion requires typing the displayed model ID for one item
or the vault ID for a batch. In a script both `--yes` and `--permanently`
are required, including when applying an approved plan. Only intact,
authenticated entries with private, unlinked contents are eligible.
For each model, Reliquary records the files and folders it would need to
recognize after an interruption. If that record would exceed the private
catalogue limit or cover more than 131,072 entries, removal stops before
moving that model. Leave the archive intact and keep the original profile.

Permanent deletion cannot be undone. It makes no guarantee of secure
erasure or space reclaimed. A device failure can leave an incomplete batch
or residual files in private staging. Stop and inspect the drive before
attempting further changes. Use `rlq list` to check for a staging warning.
A staged item may still occupy space. The catalogue checks the move against
the approval receipt and archive identity. It never resumes deletion while
reading the catalogue. Preview the remaining trash again and approve the new
selection separately. Leave staged files alone if any evidence conflicts.

Resolve interrupted moves and permanent deletions before forgetting a vault.

### Finish an interrupted deletion on Mac

1. Connect the original vault and open **My models → Unfinished operations**
   on the computer that started the deletion.
2. Match the model ID and choose **Review interrupted deletion**. Check
   the drive, destination, remaining filenames, sizes and SHA-256 values.
   A job ID by itself cannot authorize cleanup. If you see a job without
   a matching review, leave its files in place.
3. Check that you still have any copies you want to keep. Enter the full
   model ID and choose **Finish permanent deletion**. Cancelling leaves
   the remaining files alone. If the folder is already gone, **Clear
   deletion record** removes only this profile’s reminder.

### Finish an interrupted deletion in the terminal

For new removals, `trash list` includes local interrupted deletion hints by
vault and model ID. A hint can survive a completed unlink. On the original
host, select that vault and run `trash finish --model ID --dry-run`. Review
the remaining selection and approve permanent deletion again to finish just
that staged item. If the staging folder is already absent, the preview names
`RELIQUARY_HOME/drives.json` and clears only the local recovery record on
approval. A replacement appearing before application invalidates that plan.
This requires the original private signing identity, signed
ticket and approval receipt. Missing files are allowed after the catalogue
update. Extra files, changed contents, substituted directories and unsigned
older staging are refused. There is no automatic cleanup on restart.

Keep the original parent folder in place while recovery is pending.
If another copy appears at the old location, keep both copies and check
which one you want to preserve. Creating an empty folder with the same
name cannot restore the original folder identity. Recovery for older
deletions can take longer because the app checks more folders.
