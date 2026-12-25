help = Reliquary-ai · Local model archives
    Use reliquary or rlq with an absolute --vault path.
    Set RELIQUARY_HOME to a separate private directory for local records.

    save NAME                  Find up to three public Hub candidates.
    save OWNER/MODEL           Archive public files at --revision REV.
                               --variant gguf, Q4_K_M, original or archive
                               --use-hf-token opts in even for a preview.
                               Use --include or --exclude with path patterns.
    save FOLDER                Save a local folder as an archive.
    add --discover             List local provider candidates without copying.
    add FOLDER [--discover]    Preview or copy a local archive.
    list [MODEL]               Show sealed entries and last known drives.
    check MODEL --quick        Compare file details with the last full check.
    check MODEL --no-repair    Check all saved bytes without writing.
    check MODEL                Preview verified repairs.
    copy DRIVE --model ID      Copy to an existing vault.

    More commands
    vault create PATH [--name LABEL]     Set up a new vault.
    vault list | register PATH | forget ID
    check MODEL --from DRIVE --restore-to DRIVE
    settings set priority MODEL high|normal
    remove MODEL | trash list | undo | log | settings get
    recovery export MODEL --to FOLDER [--with-index] | recovery verify FOLDER

    Use --dry-run for a preview. Scripts need --yes to apply changes.
    Use --json for scripts or --plain for text.
    Hub search and save require network access.
    This development build leaves drive independence unconfirmed.
invalid = Reliquary-ai does not recognise this command. Your files are unchanged.
    Run reliquary --help to see the available options.
version = Reliquary-ai { $version }
start = This drive holds local archives saved with Reliquary-ai.
    Open models, choose a version and open files. Never run scripts found there.
    In a model folder run sha256sum -c SHA256SUMS on Linux or
    shasum -a 256 -c SHA256SUMS on macOS. Keep a second checked copy.
    Keep rlq-recover and exported evidence separately on healthy storage.
menu = Reliquary-ai · Choose a local action
save-local = Save a local folder
models = My models
check-local = Check and repair
backup = Copy to another drive
settings = Settings
guide = Help
cancel = Cancel
choose-path = Enter the full physical folder path.
choose-model = Enter the exact model name or ID.
confirm = Apply this plan? [Y/n]
risk = This may be the last checked copy. Moving it to trash frees no space.
independence = Independent storage is unconfirmed. Keep a checked second drive.
unknown = Publisher and licence are unconfirmed. Check the terms before sharing.
    This is an archive. Offline use and hardware fit are untested.
failed = Reliquary-ai could not complete this action.
safe = Keep your originals and any staged files. Review the vault before retrying.
approval = Review the plan and use --yes to apply it.
empty = No saved models were found in this vault.
historical = Last known drives may be disconnected. Check them before relying on them.
intact = The complete check passed.
damaged = The check found damage or unconfirmed evidence. Keep your originals.
done = The action finished.
kit = Reliquary-ai offline recovery
    rlq-recover verify MODEL_FOLDER --evidence EVIDENCE_FOLDER
    rlq-recover restore MODEL_FOLDER --evidence EVIDENCE_FOLDER --to NEW_FOLDER
    Use --from OTHER_MODEL_FOLDER for a second copy of the same seal.
    Review the plan before adding --yes. Choose a private destination parent.
    Use independently protected evidence from a previous verified export.
independent = Use only evidence you previously saved and kept separately.
quick-match = Quick inspection found unchanged file details. Contents were not read in full.
quick-change = File details changed or are incomplete. Run check with --no-repair.
quick-unknown = No previous full check is available. Run check with --no-repair.
remote = Saves a public archive without running it. Licence labels do not prevent a local save. Review the source terms before use. Sharing is disabled. Verified download parts stay in staging for retry.
    A failed hash or unsafe resume may require one fresh download of that file.
restricted = The source requires access or the repository may be private.
    Check the official repository page. No alternative source was tried.
paused = The download paused. Repeat the save preview for the same revision.
    Verified parts can be reused with a new approval.
token = This request sends HF_TOKEN only to the official Hugging Face origin.
    Redirects receive no credentials. Source access requirements still apply.
same-volume = Both vaults use the same volume. Use another drive for a backup.
refresh-copy = Repair the existing copy using its verified repair data.
reconcile-copy = Verify the existing copy and restore its local identity record.
verified-copy = The copy passed a full check. No model bytes need copying.
new-copy = Write a new copy and verify it before adding it to the catalogue.
offline-list = This vault is offline. These are historical entries only.
health-changed = Files changed or are incomplete. Run a full check.
health-unconfirmed = Identity or check time is unconfirmed. Verify your evidence.
health-never_checked = No full check is on record. Run a full check.
health-stale = Last full check was over 180 days ago. Check again.
health-recent = File details match a recent full check. Keep a separate backup.
unverified-candidates = These locations are unverified. Preview a selection before copying.
