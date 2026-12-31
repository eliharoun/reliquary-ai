"""Require each native Windows writer test to pass, even if a filter stops matching."""
import argparse
import re
import subprocess
import sys


CASES = tuple("fsx::windows_read::writer_tests::" + name for name in (
    "windows_lock_lifetime",
    "private::windows_file_is_private_before_first_byte_and_after_sync",
    "private::windows_parent_acl_change_blocks_creation_without_leaving_a_file",
    "private::windows_file_acl_change_invalidates_same_empty_file",
    "profile::windows_profile_protected_at_creation",
    "profile::windows_profile_collision_preserves_intervening_entry",
    "profile::windows_profile_rejects_detached_ancestor",
    "profile::journal::windows_locked_append",
    "profile::journal::windows_torn_refusal",
    "profile::journal::windows_replaced_lock",
    "profile::journal::windows_lock_owner_changed",
    "profile::journal::windows_lock_reacquired",
    "profile::metadata::windows_metadata_private_staging",
    "profile::metadata::windows_metadata_changed_bytes",
    "profile::metadata::windows_metadata_substituted_name",
    "profile::restore::windows_stage_reconstructed_payload",
    "profile::restore::windows_stage_bad_ranges",
    "profile::restore::windows_stage_interrupted",
    "profile::restore::windows_stage_wrong_identity",
    "profile::restore::windows_stage_changed_permissions",
))

JOURNAL_PROBE = "fsx::windows_read::writer_tests::profile::journal::windows_locked_append"
FLUSH_PROBE = "windows::directory_flush_probe"
RECOVERY_PROBE = "windows::exit_after_promotion"
METADATA_PROBE = "windows::metadata::exit_after_metadata"
PROMOTION = (
    "promotion_requires_the_exact_transition",
    "promotion_order::all_stops_preserve_the_first_error",
    "promotion_order::recovery_never_repeats_rename_or_skips_a_check",
    "metadata_order::publication_requires_stable_review_and_readback",
    "metadata_order::restart_requires_exact_records",
    "metadata_order::sync_requires_both_observations",
    "windows_acl::exact_private_descriptors_only",
    "windows::metadata::create_and_collision",
    "windows::metadata::replace_reviewed_file",
    "windows::metadata::changed_review",
    "windows::metadata::changed_private_access",
    "windows::metadata::writer_contention",
    "windows::metadata::restore::restart_sealed_restore",
    "windows::metadata::lost_response",
    "windows::metadata::exit_before_metadata",
    METADATA_PROBE,
    "windows::published_identity_and_payload",
    "windows::collision_after_review",
    "windows::source_replaced_after_review",
    "windows::destination_detached_after_review",
    "windows::lost_acknowledgement",
    "windows::exit_before_promotion",
    RECOVERY_PROBE,
    FLUSH_PROBE,
)


PROBES = {
    JOURNAL_PROBE: b"RLQ_JOURNAL_FLUSH",
    FLUSH_PROBE: b"RLQ_DIRECTORY_FLUSH",
    RECOVERY_PROBE: b"RLQ_RECOVERY_FLUSH",
    METADATA_PROBE: b"RLQ_METADATA_FLUSH",
}

STEPS = {f"RLQ_STEP={step}".encode("ascii"): f"RLQ_STEP={step}" for step in (
    "root", "stage", "destination", "payload", "reopen", "exercise", "ready",
    "rename", "reconcile", "profile", "acl", "file_acl", "file_owner", "parent_acl", "metadata", "writer", "cleanup",
)}
ERRORS = {kind.encode("ascii"): f"Error: Failure({kind})" for kind in (
    "NotFound", "PermissionDenied", "AlreadyExists", "WouldBlock", "NotADirectory",
    "IsADirectory", "DirectoryNotEmpty", "ReadOnlyFilesystem", "FilesystemLoop",
    "InvalidInput", "InvalidData", "TimedOut", "WriteZero", "StorageFull", "NotSeekable",
    "QuotaExceeded", "FileTooLarge", "ResourceBusy", "ExecutableFileBusy", "Deadlock",
    "CrossesDevices", "TooManyLinks", "InvalidFilename", "Interrupted", "Unsupported",
    "UnexpectedEof", "OutOfMemory", "BrokenPipe", "Other", "Uncategorized",
)}


def failure_details(lines, case):
    header = f"---- {case} stdout ----".encode("ascii")
    if lines.count(header) != 1:
        return ()
    step = error = None
    for line in lines[lines.index(header) + 1:]:
        if line.startswith((b"----", b"test ", b"failures:", b"successes:")):
            break
        # The innermost inspect_err fires before the enclosing operation.
        step = step or STEPS.get(line)
        if not error:
            match = re.fullmatch(
                rb"Error: Failure\(([A-Za-z]+)(?:, (?:None|Some\(WriterInfo\(\.\.\)\)), "
                rb"(?:None|Some\(-?[0-9]+\)))?\)", line)
            if match:
                error = ERRORS.get(match[1])
    return tuple(value for value in (step, error) if value)


def flush_outcome(lines, case):
    # The isolated test uses println! and libtest --show-output. A marker
    # attributed to any other case is not evidence from the flush probe.
    header = f"---- {case} stdout ----".encode("ascii")
    name = PROBES[case]
    markers = [i for i, line in enumerate(lines) if name in line]
    if len(markers) != 1 or lines.count(header) != 1 or markers[0] != lines.index(header) + 1:
        raise SystemExit(f"Missing, duplicate or misplaced flush evidence for {case}")
    outcomes = {
        name + b"=accepted": "OS acknowledgement only. Power-loss durability remains unverified.",
    }
    if case == JOURNAL_PROBE:
        outcomes[name + b"=unsupported"] = "Qualification blocked. Journal flush unsupported."
    elif case == METADATA_PROBE:
        outcomes[name + b"=unsupported"] = "Qualification blocked. Metadata flush unsupported."
    else:
        outcomes[name + b"=unsupported_destination"] = "Qualification blocked. Destination directory flush unsupported."
        outcomes[name + b"=unsupported_source"] = "Qualification blocked. Source directory flush unsupported."
    if case == FLUSH_PROBE:
        outcomes[name + b"=unsupported_stage"] = "Qualification blocked. Staging directory flush unsupported."
    marker = lines[markers[0]]
    if marker not in outcomes:
        raise SystemExit(f"Invalid flush evidence for {case}")
    return marker.decode("ascii"), outcomes[marker]


def check(output, status, cases=CASES, *, require_flush=False):
    # Only print fixed case names. Panic output may include host paths or ACLs.
    lines = output.splitlines()
    passed = status == 0
    for case in cases:
        prefix = b"test " + case.encode("ascii") + b" ... "
        results = [line for line in lines if line.startswith(prefix)]
        if results != [prefix + b"ok"]:
            details = failure_details(lines, case) if results == [prefix + b"FAILED"] else ()
            print("FAILED, skipped or missing", case, *details)
            passed = False
        elif case not in PROBES:
            print("PASS", case)
    if not passed:
        raise SystemExit("Windows writer test evidence incomplete")
    observations = [flush_outcome(lines, case) for case in PROBES if case in cases]
    for marker, outcome in observations:
        print(marker, outcome)
    if require_flush and (not observations or any(
            not marker.endswith("=accepted") for marker, _ in observations)):
        raise SystemExit("Windows write qualification blocked by missing or unsupported flush")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(allow_abbrev=False)
    parser.add_argument("--promotion", action="store_true")
    parser.add_argument("--require-flush", action="store_true",
                        help="Require OS acknowledgement for every flush in this suite")
    args = parser.parse_args()
    if sys.platform != "win32":
        raise SystemExit("Windows writer evidence requires a Windows runner")
    if args.promotion:
        cases = PROMOTION
        command = ["cargo", "+1.100.1", "test", "--offline", "--locked", "--manifest-path",
                   "tests/windows-promotion/Cargo.toml", "--test", "promotion"]
    else:
        cases = CASES
        command = ["cargo", "test", "--offline", "--locked", "-p", "rlq-vault", "--lib"]
    trial = subprocess.run(
        [*command, "--", "--exact", "--format", "pretty", "--color", "never",
         "--test-threads=1", "--show-output", *cases],
        capture_output=True, close_fds=True, timeout=900,
    )
    check(trial.stdout, trial.returncode, cases, require_flush=args.require_flush)
