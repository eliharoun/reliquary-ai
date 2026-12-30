"""Require each native Windows writer test to pass, even if a filter stops matching."""
import argparse
import subprocess
import sys


CASES = tuple("fsx::windows_read::writer_tests::" + name for name in (
    "private::windows_file_is_private_before_first_byte_and_after_sync",
    "private::windows_parent_acl_change_blocks_creation_without_leaving_a_file",
    "private::windows_file_acl_change_invalidates_same_empty_file",
    "profile::windows_profile_protected_at_creation",
    "profile::windows_profile_collision_preserves_intervening_entry",
    "profile::windows_profile_rejects_detached_ancestor",
))

PROMOTION = (
    "windows::published_identity_and_payload",
    "windows::collision_after_review",
    "windows::source_replaced_after_review",
    "windows::destination_detached_after_review",
    "windows::lost_acknowledgement",
    "windows::exit_before_promotion",
    "windows::exit_after_promotion",
)


def check(output, status, cases=CASES):
    # Only print fixed case names. Panic output may include host paths or ACLs.
    lines = output.splitlines()
    passed = status == 0
    for case in cases:
        prefix = b"test " + case.encode("ascii") + b" ... "
        results = [line for line in lines if line.startswith(prefix)]
        if results == [prefix + b"ok"]:
            print("PASS", case)
        else:
            print("FAILED, skipped or missing", case)
            passed = False
    if not passed:
        raise SystemExit("Windows writer test evidence incomplete")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(allow_abbrev=False)
    parser.add_argument("--promotion", action="store_true")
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
         "--test-threads=1", *cases],
        capture_output=True, close_fds=True, timeout=900,
    )
    check(trial.stdout, trial.returncode, cases)
