"""Disposable desktop source browsing, review and download over local TLS."""

import datetime
import hashlib
import json
import os
import signal
import ssl
import sys
import subprocess
import tempfile
import threading
import tomllib
from contextlib import ExitStack
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from https_gate import REPO, REV, tls
from provider_review import NAME, SECOND_REV, gguf

body = b"desktop source"
chat_body = gguf()
chat_path = f"/{REPO}/resolve/{SECOND_REV}/{NAME}"
filtered_repo = "synthetic/patterns"
filtered_metadata = f"/api/models/{filtered_repo}/revision/{REV}?blobs=true"
filtered_prefix = f"/{filtered_repo}/resolve/{REV}/"
filtered_files = {
    "docs/deep/keep.txt": b"nested guide",
    "docs/draft/omit.txt": b"excluded draft",
    "images/a1.bin": b"one digit",
    "images/a12.bin": b"two digits",
    "root.txt": b"top-level",
    "README.md": b"model card",
    **{f"assets/page-{i}.png": b"optional" for i in range(12)},
    NAME: chat_body,
}
requests = []
payloads = []
denied = False
changed = False
stall = False
started = threading.Event()
resume = threading.Event()

# Exercise the same pinned weights, projector and Git card as the offline
# planner. This fixture serves metadata only, never synthetic weight bytes.
with Path("data/models.toml").open("rb") as source:
    models = tomllib.load(source)["models"]
vision = next(m for m in models if m["reason"] == "vision")
pin = dict(repo=vision["repo"], revision=vision["revision"])
metadata_path = f"/api/models/{pin['repo']}/revision/{pin['revision']}?blobs=true"
helpers = json.loads(Path("data/helpers.json").read_bytes())["candidates"]
helper_paths = {f"/api/models/{h['repo']}/revision/{h['revision']}?blobs=true": h for h in helpers}
helper = helpers[0]
helper_path = next(iter(helper_paths))
helper_card = next(f for m in models if m["repo"] == helper["repo"] and m["revision"] == helper["revision"]
                   for f in m["files"] if f["role"] == "card")


def helper_metadata(entry, drift):
    size = entry["weight_bytes"] + int(drift == "size")
    digest = "0"*64 if drift == "hash" else entry["sha256"]
    licence = "custom" if drift == "licence" else entry["licence"]
    siblings = [dict(rfilename=entry["path"], size=size, lfs=dict(size=size, sha256=digest))]
    if entry == helper:
        siblings.append(dict(rfilename=helper_card["path"], size=helper_card["size"],
                             blobId="0"*40 if drift == "card" else helper_card["hash"]))
    return json.dumps(dict(id=entry["repo"], sha=entry["revision"], private=False, gated=False,
                           cardData=dict(license=licence), siblings=siblings)).encode()


def helper_reviews(send, approve, active, other, controls, root, server):
    fields = dict(drive=other, digest=helper["sha256"])
    snapshot = {p: p.stat().st_mtime_ns for p in root.rglob("*")}
    before = len(requests)
    send("helperdownload", drive=other, error="INVALID_INPUT")
    send("helperdownload", digest=helper["sha256"], error="INVALID_INPUT")
    for bad in (dict(digest="0"*64), dict(digest=None), dict(drive="invalid"), dict(use_hf_token=True),
                dict(variant="archive"), dict(repo=REPO), dict(revision=REV), dict(target=active),
                dict(limit=None), dict(between=None), dict(limit="0MB/s"), dict(between="09:00-09:00")):
        send("helperdownload", **dict(fields, **bad), error="INVALID_INPUT")
    assert len(requests) == before
    for drift in ("hash", "size", "licence", "card"):
        server.helper_drift = drift
        send("helperdownload", **fields, error="PLAN_CHANGED")
    server.helper_drift = None
    assert requests[before:] == [(helper_path, None)]*4
    weight = dict(path=helper["path"], size=helper["weight_bytes"], algorithm="sha256",
                  hash=helper["sha256"], role="weights")
    for drive, options in [(active, {}), (other, controls)]:
        before = len(requests)
        plan = send("helperdownload", drive=drive, digest=helper["sha256"], **options)
        assert requests[before:] == [(helper_path, None)]
        assert plan["vault_id"] == drive and plan["caller"] == "desktop"
        assert plan["network"] and not plan["offline"] and not plan["disclosure"] and not plan["execution"]
        source, remote = plan["input"], plan["remote"]
        assert source["repo"] == helper["repo"] and source["variant"] == helper["path"]
        assert source["revision"] == remote["revision"] == helper["revision"]
        assert remote["source_url"] == f"https://huggingface.co/{helper['repo']}/tree/{helper['revision']}"
        assert remote["uploader"] == helper["repo"].split("/")[0]
        assert not any(source.get(k) for k in ("include", "exclude", "expected", "cached_token", "use_hf_token"))
        assert all(source.get(k) == options.get(k) for k in controls)
        assert remote["licence"] == helper["licence"] == "apache-2.0" and remote["variant"] == "gguf"
        assert sorted(remote["selected"], key=lambda f: f["path"]) == sorted([weight, helper_card], key=lambda f: f["path"])
        assert plan["download_bytes"] == weight["size"] + helper_card["size"]
        send("cancel")
        approve(plan, error="PLAN_USED")
        assert requests[before:] == [(helper_path, None)]
    stale = send("helperdownload", **fields)
    before = len(requests)
    server.helper_drift = "card"
    approve(stale, error="PLAN_CHANGED")
    server.helper_drift = None
    approve(stale, error="PLAN_USED")
    assert requests[before:] == [(helper_path, None)] and not payloads
    assert snapshot == {p: p.stat().st_mtime_ns for p in root.rglob("*")}


def recommendation_metadata(changed_role):
    siblings = []
    for item in vision["files"]:
        digest = item["hash"]
        if item["role"] == changed_role:
            digest = "0" * len(digest)
        file = dict(rfilename=item["path"], size=item["size"])
        if item["algorithm"] == "sha256":
            file["lfs"] = dict(size=item["size"], sha256=digest)
        else:
            assert item["algorithm"] == "git-blob-sha1"
            file["blobId"] = digest
        siblings.append(file)
    return json.dumps(
        dict(
            id=pin["repo"],
            sha=pin["revision"],
            private=False,
            gated=False,
            cardData=dict(license=vision["licence"]),
            siblings=siblings,
        )
    ).encode()


class Source(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_HEAD(self):
        assert self.path == "/desktop.bin"
        requests.append((self.path, self.headers.get("Authorization")))
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.direct_headers()
        self.end_headers()

    def direct_headers(self):
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("ETag", '"desktop"')
        self.send_header("Accept-Ranges", "bytes")

    def do_GET(self):
        requests.append((self.path, self.headers.get("Authorization")))
        if denied or self.server.source_restricted:
            self.send_error(403)
            return
        if self.path in (
            "/api/models?sort=downloads&limit=50",
            "/api/models?sort=lastModified&limit=50",
        ):
            data = json.dumps(
                [
                    dict(id=REPO, downloads=32),
                    dict(id="gated/" + "m" * 100, gated="auto"),
                ]
            ).encode()
            self.send_response(200)
        elif self.path.startswith("/api/models?search=demo"):
            data = json.dumps(
                [dict(id=f"synthetic/item{i}") for i in range(8)]
                + [dict(id="../bad"), dict(id="synthetic/item1")]
            ).encode()
            self.send_response(200)
        elif self.path == metadata_path:
            data = recommendation_metadata(self.server.changed_role)
            self.send_response(200)
        elif self.path in helper_paths:
            data = helper_metadata(helper_paths[self.path], self.server.helper_drift)
            self.send_response(200)
        elif self.path in (filtered_metadata, filtered_metadata.replace(REV, "main")):
            siblings = []
            for name, raw in filtered_files.items():
                sha = hashlib.sha256(raw).hexdigest()
                if self.server.selection_changed and name == "docs/deep/keep.txt":
                    sha = "e" * 64
                siblings.append(dict(rfilename=name, size=len(raw), lfs=dict(size=len(raw), sha256=sha)))
            data = json.dumps(dict(id=filtered_repo, sha=REV, private=False, gated=False,
                                   siblings=siblings)).encode()
            self.send_response(200)
        elif self.path == f"/api/models/{REPO}/revision/{SECOND_REV}?blobs=true":
            weight = dict(size=len(chat_body), sha256=hashlib.sha256(chat_body).hexdigest())
            data = json.dumps(dict(
                id=REPO, sha=SECOND_REV, private=False, gated=False,
                siblings=[dict(rfilename=NAME, size=len(chat_body), lfs=weight)],
            )).encode()
            self.send_response(200)
        elif self.path.startswith((f"/api/models/{REPO}/revision/", "/api/models/synthetic/other/revision/")):
            other = self.path.startswith("/api/models/synthetic/other/")
            drift = other and self.server.pack_changed and len(payloads) > self.server.pack_before
            sha = "e" * 64 if changed or drift else hashlib.sha256(body).hexdigest()
            data = json.dumps(
                dict(
                    id="synthetic/other" if other else REPO,
                    sha=REV,
                    private=False,
                    gated=False,
                    cardData=dict(license="custom"),
                    siblings=[
                        dict(
                            rfilename="other.bin" if other else "file.bin",
                            size=len(body),
                            lfs=dict(size=len(body), sha256=sha),
                        ),
                        *([dict(rfilename="skip.bin", size=4, lfs=dict(
                            size=4, sha256=hashlib.sha256(b"skip").hexdigest()
                        ))] if self.server.native_selection and not other else []),
                    ],
                )
            ).encode()
            self.send_response(200)
        else:
            payloads.append(self.path)
            if self.path.startswith(filtered_prefix):
                data = filtered_files[self.path.removeprefix(filtered_prefix)]
            else:
                assert self.path in (f"/{REPO}/resolve/{REV}/file.bin", f"/synthetic/other/resolve/{REV}/other.bin", "/desktop.bin", chat_path)
                data = chat_body if self.path == chat_path else body
            if self.headers.get("Range"):
                self.send_response(206)
                self.send_header("Content-Range", f"bytes 0-{len(data)-1}/{len(data)}")
            else:
                assert self.path == "/desktop.bin"
                self.send_response(200)
            if self.path == "/desktop.bin":
                self.direct_headers()
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        if stall and self.path.endswith("file.bin"):
            started.set()
            resume.wait(15)
        if self.server.source_hold.is_set():
            self.wfile.write(data[:1])
            self.server.source_started.set()
            self.server.source_resume.wait(15)
            try:
                self.wfile.write(data[1:])
            except (BrokenPipeError, ConnectionResetError, ssl.SSLEOFError):
                pass
            return
        self.wfile.write(data)


def large_previews(send, approve, active, other, controls, root, server):
    # These plans require room for the actual multi-GiB models, even though
    # the fixture never supplies those payloads.
    helper_reviews(send, approve, active, other, controls, root, server)
    before = len(requests)
    send("recommend", repo=REPO, revision=REV, error="INVALID_INPUT")
    send("recommend", repo=pin["repo"], revision=REV, error="PLAN_CHANGED")
    send("recommend", **pin, target=str(root), error="NOT_FOUND")
    send("recommend", **pin, limit="0MB/s", error="INVALID_INPUT")
    send("recommend", **pin, between="09:00-09:00", error="INVALID_INPUT")
    for extra in [
        dict(use_hf_token=True),
        dict(include=["*"]),
        dict(variant="archive"),
    ]:
        send("recommend", **pin, **extra, error="INVALID_INPUT")
    assert len(requests) == before
    for role in ("weights", "projector", "card"):
        server.changed_role = role
        send("recommend", **pin, error="PLAN_CHANGED")
    server.changed_role = None
    assert requests[before:] == [(metadata_path, None)] * 3
    paths = {f["role"]: f["path"] for f in vision["files"]}
    snapshot = {p: p.stat().st_mtime_ns for p in root.rglob("*")}
    for destination, flags in [(other, dict(target=other, **controls)), (active, {})]:
        before = len(requests)
        review = send("recommend", **pin, **flags)
        assert requests[before:] == [(metadata_path, None)] and not payloads
        assert review["vault_id"] == destination and review["caller"] == "desktop"
        assert review["network"] and not review["offline"]
        assert not review["execution"] and not review["disclosure"]
        request, remote = review["input"], review["remote"]
        assert all(request[k] == v for k, v in pin.items())
        assert all(request.get(k) == flags.get(k) for k in controls)
        assert request["variant"] == paths["weights"]
        assert request["include"] == [paths["projector"]] and not request["exclude"]
        assert remote["revision"] == pin["revision"] and remote["variant"] == "gguf"
        assert sorted(remote["selected"], key=lambda f: f["path"]) == sorted(
            vision["files"], key=lambda f: f["path"]
        )
        assert review["download_bytes"] == sum(f["size"] for f in vision["files"])
        send("cancel")
        approve(review, error="PLAN_USED")
    assert snapshot == {p: p.stat().st_mtime_ns for p in root.rglob("*")}
    # An approval must recheck even the Git card before requesting weights.
    stale = send("recommend", **pin, target=other)
    before = len(requests)
    server.changed_role = "card"
    approve(stale, error="PLAN_CHANGED")
    server.changed_role = None
    assert requests[before:] == [(metadata_path, None)]
    assert not payloads



def filtered_hub(send, approve, check_saved, root, server, active, other):
    source = dict(repo=filtered_repo, revision=REV, variant="archive")
    fields = dict(**source, drive=active)
    before = len(requests)
    first = len(payloads)
    for key in ("include", "exclude"):
        send("hub", **source, **{key: "**.txt"}, error="INVALID_INPUT")
        for bad in (None, ["**.txt"], "../folder", "/file", "a\\b", "a//b", "a/./b",
                    "\n".join(["*"] * 33), " " * 4095 + "é"):
            send("hub", **fields, **{key: bad}, error="INVALID_INPUT")
    send("hub", **source, drive=other, include="**.txt", error="PLAN_CHANGED")
    assert len(requests) == before
    # The engine chooses the primary weight and keeps companion metadata
    # for a runnable selection. Neither can be excluded in GGUF mode.
    for required in (NAME, "README.md"):
        send("hub", **dict(fields, variant="gguf"), exclude=required, error="INVALID_INPUT")
    send("hub", **fields, include="docs/*.txt", error="INVALID_INPUT")
    send("hub", **fields, exclude="not-present", error="INVALID_INPUT")
    send("hub", **fields, include="*.txt", exclude="root.txt", error="INVALID_INPUT")
    assert requests[before:] == [(filtered_metadata, None)] * 5
    # Blank lines and CRLF are ignored, while * stays in one component
    # and ** can cross directories. An exclusion beats an explicit match.
    patterns = dict(include="  **.txt  \r\n \n images/a?.bin \n",
                    exclude=" *.txt\n docs/draft/* \n")
    plan = send("hub", **fields, **patterns)
    assert plan["vault_id"] == active and plan["caller"] == "desktop"
    assert plan["input"]["include"] == ["**.txt", "images/a?.bin"]
    assert plan["input"]["exclude"] == ["*.txt", "docs/draft/*"]
    selected = {"docs/deep/keep.txt", "images/a1.bin"}
    excluded = {"docs/draft/omit.txt", "root.txt"}
    assert {f["path"] for f in plan["remote"]["selected"]} == selected
    assert sorted(plan["remote"]["excluded"]) == sorted(
        [name, len(raw), "excluded" if name in excluded else "unselected"]
        for name, raw in filtered_files.items() if name not in selected
    )
    assert plan["download_bytes"] == sum(len(filtered_files[name]) for name in selected)
    assert len(payloads) == first
    server.selection_changed = True
    try:
        approve(plan, error="PLAN_CHANGED")
    finally:
        server.selection_changed = False
    approve(plan, error="PLAN_USED")
    assert len(payloads) == first
    plan = send("hub", **fields, **patterns)
    receipt = approve(plan)
    approve(plan, error="PLAN_USED")
    check_saved(plan, receipt)
    assert sorted(payloads[first:]) == sorted(filtered_prefix + name for name in selected)
    (guide,) = (root / "Travel/models").rglob("files/docs/deep/keep.txt")
    saved = guide.parents[2]
    assert {p.relative_to(saved).as_posix(): p.read_bytes()
            for p in saved.rglob("*") if p.is_file()} == {name: filtered_files[name] for name in selected}


def trial(root, server):
    global denied, changed, stall
    env = dict(
        HOME=str(root),
        RELIQUARY_HOME=str(root / "home"),
        HF_TOKEN="unused",
        RLQ_FIXTURE_PORT=str(server.server_port),
        RLQ_FIXTURE_CA=(root / "ca.pem").read_text(),
    )
    binary = "target/fixture-gallery"
    assert b"RLQ_FIXTURE_PORT" in Path(binary).read_bytes()
    with ExitStack() as workers:
        def start(environment):
            return workers.enter_context(subprocess.Popen(
                [binary], env=environment, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
            ))

        worker = start(env)

        def send(op, error=None, expect_sealed=0, **fields):
            print(json.dumps(dict(op=op, **fields)), file=worker.stdin, flush=True)
            while True:
                reply = json.loads(worker.stdout.readline())
                if "event" not in reply:
                    assert reply.get("error") == error, (op, reply)
                    assert len(reply.get("sealed", [])) == expect_sealed, reply
                    return reply.get("result")

        def approve(plan, **kwargs):
            return send("approve", hash=plan["plan_hash"], **kwargs)

        if "--native-refresh" in sys.argv:
            from gallery_host import compile_host
            approve(send("create", folder=str(root), name="Travel"))
            drive = send("list")["collection"]["id"]
            first = approve(send("hub", repo=REPO, revision=SECOND_REV, variant="gguf"))
            worker.stdin.close()
            assert worker.wait(timeout=10) == 0
            before = len(requests)
            compile_host(root, dict(env, RLQ_REFRESH_SMOKE="1"))
            for offline in ("1", "0"):
                subprocess.run(
                    [root / "preview", root, "--source-refresh", drive, first["model_id"]],
                    env=dict(env, RELIQUARY_OFFLINE=offline), check=True, timeout=85,
                )
                # The fixture's main differs from the saved pin. Check both
                # metadata responses in order, with no new downloads.
                revisions = [] if offline == "1" else ["main", SECOND_REV]
                assert requests[before:] == [
                    (f"/api/models/{REPO}/revision/{rev}?blobs=true", None) for rev in revisions
                ]
            assert payloads == [chat_path]
            return

        if "--native-packs" in sys.argv:
            from gallery_packs import native_receipts
            approve(send("create", folder=str(root), name="Travel"))
            drive = send("list")["collection"]["id"]
            first = approve(send("hub", repo=REPO, revision=REV, variant="archive"))
            worker.stdin.close()
            assert worker.wait(timeout=10) == 0
            assert payloads == [f"/{REPO}/resolve/{REV}/file.bin"]
            native_receipts(root, env, drive, first["model_id"], [
                (REV, "archive", "file.bin", body), (SECOND_REV, "gguf", NAME, chat_body)
            ], REPO)
            assert payloads == [f"/{REPO}/resolve/{REV}/file.bin", chat_path]
            assert all(auth is None for _, auth in requests)
            return

        def check_saved(plan, receipt, status="archive_only"):
            before = len(requests)
            drive, model = receipt["vault_id"], receipt["model_id"]
            assert drive == plan["vault_id"] == active
            assert receipt["operation_id"] == plan["plan_id"] != model
            collection = send("list", drive=drive)["collection"]
            assert collection["id"] == drive
            (saved,) = (row for row in collection["models"] if row["id"] == model)
            assert saved["confirmed"]
            inspection = send("inspect", model=model)
            scan = inspection["scan"]
            assert not inspection["issue"] and scan["intact"]
            assert scan["vault_id"] == drive and scan["model"] == saved
            result = send("runcheck", drive=drive, model=model)
            report = result["report"]
            assert result["vault_id"] == drive and report["model_id"] == model
            assert report["status"] == status and not report["execution"] and not report["history"]
            if status == "missing_runtime":
                assert report["inputs"]["weight_bytes"] == len(chat_body)
            send("runcheck", drive=drive, model=plan["plan_id"], error="NOT_FOUND")
            send("runcheck", drive=other, model=model, error="PLAN_CHANGED")
            assert len(requests) == before
            return saved

        assert not send("list")["drives"] and not requests
        send("browse", order="invalid", error="INVALID_INPUT")
        assert not requests
        for order in ("downloads", "recent"):
            public, gated = send("browse", order=order)
            assert (
                public["repo"] == REPO
                and public["downloads"] == 32
                and gated["restricted"]
            )
        assert len(send("search", term="demo")) == 8
        info = send("repository", repo=REPO, revision="main")
        assert info["revision"] == REV and info["files"][0]["path"] == "file.bin"
        approve(send("create", folder=str(root), name="Travel"))
        active = send("list")["collection"]["id"]
        assert send("sourcealerts") == dict(vault_id=active, state="off")
        send("reviewalerts", enabled="on", error="INVALID_INPUT")
        before = len(requests)
        forecast = send("spaceplan", size="250GB", uses="vision", priority="models")
        assert not forecast["uncovered"] and len(requests) == before
        choice = dict(repo=REPO, revision=REV, variant="archive")
        send("hub", **choice, use_hf_token=True, error="INVALID_INPUT")
        send(
            "hub", repo=REPO, revision="main", variant="archive", error="INVALID_INPUT"
        )
        send("direct", url="http://localhost/a.bin", error="SOURCE_RESTRICTED")
        now = datetime.datetime.now()
        window = (now - datetime.timedelta(hours=2)).strftime("%H:%M-") + (
            now + datetime.timedelta(hours=2)
        ).strftime("%H:%M")
        controls = dict(limit="5MB/s", between=window)
        row = next(r for r in forecast["recommendations"] if r["repo"] == pin["repo"])
        assert row["revision"] == pin["revision"] and "vision" in row["covers"]
        approve(send("create", folder=str(root), name="Archive"))
        (other,) = (
            d["id"] for d in send("list", drive=active)["drives"] if d["id"] != active
        )
        if "--source-checks" not in sys.argv:
            large_previews(send, approve, active, other, controls, root, server)
        before = len(requests)
        send("hub", **choice, limit="0MB/s", error="INVALID_INPUT")
        send("hub", **choice, between="09:00-09:00", error="INVALID_INPUT")
        assert len(requests) == before
        plan = send("hub", **choice, **controls)
        assert all(plan["input"][k] == v for k, v in controls.items())
        assert plan["network"] and not plan["offline"] and plan["caller"] == "desktop"
        assert not plan["disclosure"] and not plan["execution"] and not payloads
        send("cancel")
        approve(plan, error="PLAN_USED")
        # Approval outside the permitted hours can check metadata but must
        # remain cancellable before a single payload request reaches us.
        closed = (now + datetime.timedelta(hours=5)).strftime("%H:%M-") + (
            now + datetime.timedelta(hours=6)
        ).strftime("%H:%M")
        def stop_waiting(waiting):
            prior_payloads = list(payloads)
            stop = threading.Timer(1.5, worker.send_signal, args=(signal.SIGUSR1,))
            stop.start()
            try:
                approve(waiting, error="CANCELLED")
            finally:
                stop.cancel()
                stop.join()
            assert payloads == prior_payloads

        if "--source-checks" not in sys.argv:
            send("list", drive=other)
            curated = send("recommend", **pin, between=closed)
            stop_waiting(curated)
            send("rememberhub", drive=other, job=curated["plan_id"],
                 hash=curated["plan_hash"], error="PLAN_USED")
            send("list", drive=active)
        waiting = send("hub", **choice, between=closed)
        stop_waiting(waiting)
        before = len(requests)
        approve(waiting, error="PLAN_USED")
        assert len(requests) == before
        plan = send("hub", **choice)
        changed = True
        approve(plan, error="PLAN_CHANGED")
        changed = False
        denied = True
        send("hub", **choice, error="SOURCE_RESTRICTED")
        denied = False
        assert not payloads
        server.native_selection = True  # Include a second file only the filters omit.
        pinned = dict(choice, drive=active, include="file.bin\nskip.bin", exclude="skip.*")
        assert send("savedhub") == {"empty": True}
        plan = send("hub", **pinned, limit=controls["limit"])
        interrupted = plan["plan_id"]
        stall = True

        def interrupt():
            if started.wait(15):
                worker.send_signal(signal.SIGUSR1)

        thread = threading.Thread(target=interrupt)
        thread.start()
        try:
            approve(plan, error="CANCELLED")
        finally:
            resume.set()
            thread.join()
        assert started.is_set() and not list((root / "Travel" / "models").glob("*/*"))
        (paused,) = (root / "Travel" / ".reliquary" / "staging").glob("transfer-*")
        assert list(paused.rglob("data.part"))
        stall = False
        # The interrupted transfer retained staging, not authority. Only a
        # fresh review can contact the pinned metadata endpoint again.
        before, attempts = len(requests), list(payloads)
        remember = dict(drive=active, job=interrupted, hash=plan["plan_hash"])
        shortcut = send("rememberhub", **remember)
        digest = shortcut["digest"]
        assert len(digest) == 64 and all(c in "0123456789abcdef" for c in digest)
        assert shortcut == dict(drive=active, job=interrupted, digest=digest,
                                repo=REPO, revision=REV)
        send("rememberhub", **remember, error="PLAN_USED")
        assert send("savedhub") == shortcut
        approve(plan, error="PLAN_USED")
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0

        # Restart fully offline. Merely viewing or restoring the shortcut
        # must not mutate the private profile, vault, or transfer checkpoint.
        def snapshot():
            return {p: (s.st_ino, s.st_size, s.st_mtime_ns)
                    for p in root.rglob("*") for s in (p.lstat(),)}

        worker = start(dict(env, RELIQUARY_OFFLINE="1"))
        assert send("list", drive=active)["offline"]
        prior = snapshot()
        assert send("savedhub") == shortcut
        send("restorehub", drive=other, digest=digest, error="PLAN_CHANGED")
        restored = send("restorehub", drive=active, digest=digest)
        assert restored == dict(shortcut, variant="archive", include=pinned["include"],
                                exclude=pinned["exclude"], limit=controls["limit"])
        approve(plan, error="PLAN_USED")
        assert snapshot() == prior
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0

        worker = start(env)
        assert not send("list", drive=active)["offline"]
        assert send("restorehub", drive=active, digest=digest) == restored
        approve(plan, error="PLAN_USED")
        send("hub", **dict(pinned, drive=other), error="PLAN_CHANGED")
        assert len(requests) == before and payloads == attempts
        retry = send("hub", **{k: v for k, v in restored.items() if k not in ("digest", "job")})
        metadata = (f"/api/models/{REPO}/revision/{REV}?blobs=true", None)
        assert requests[before:] == [metadata] and payloads == attempts
        assert retry["vault_id"] == active and retry["input"] == plan["input"]
        assert retry["remote"]["selected"] == plan["remote"]["selected"]
        assert retry["plan_id"] != interrupted and retry["plan_hash"] != plan["plan_hash"]
        approve(plan, error="PLAN_CHANGED")
        approve(retry, error="PLAN_USED")
        assert requests[before:] == [metadata] and payloads == attempts
        assert list(paused.rglob("data.part"))
        # A second genuine interruption cannot replace an existing shortcut.
        blocked = send("hub", **pinned, between=closed)
        stop = threading.Timer(1.5, worker.send_signal, args=(signal.SIGUSR1,))
        stop.start()
        try:
            approve(blocked, error="CANCELLED")
        finally:
            stop.cancel()
            stop.join()
        assert payloads == attempts
        before = len(requests)
        send("rememberhub", drive=active, job=blocked["plan_id"],
             hash=blocked["plan_hash"], error="PLAN_CHANGED")
        assert send("savedhub") == shortcut
        assert len(requests) == before
        # A fresh review can also change the speed limit and time window.
        plan = send("hub", **pinned, **controls)
        assert requests[before:] == [metadata] and payloads == attempts
        assert all(plan["input"][k] == v for k, v in controls.items())
        assert plan["plan_id"] not in (interrupted, retry["plan_id"])
        staging = root / "Travel" / ".reliquary" / "staging"
        untouched = staging / "transfer-unrelated"
        untouched.mkdir(mode=0o700)
        (untouched / "data.part").write_bytes(b"unrelated")
        receipt = approve(plan)
        server.native_selection = False
        assert list(staging.glob("transfer-*")) == [untouched]
        assert (untouched / "data.part").read_bytes() == b"unrelated"
        assert interrupted not in (receipt["operation_id"], receipt["model_id"])
        before, attempts = len(requests), list(payloads)
        send("restorehub", drive=active, digest=digest, error="PLAN_CHANGED")
        wrong = ("0" if digest[0] != "0" else "1") + digest[1:]
        send("forgethub", digest=wrong, confirmation="REMOVE", error="PLAN_CHANGED")
        send("forgethub", digest=digest, confirmation="remove", error="SOURCE_RESTRICTED")
        assert send("savedhub") == shortcut
        assert send("forgethub", digest=digest, confirmation="REMOVE") == {"removed": True}
        assert send("savedhub") == {"empty": True}
        assert len(requests) == before and payloads == attempts
        archived = check_saved(plan, receipt)
        assert next((root / "Travel").rglob("file.bin")).read_bytes() == body
        from gallery_source_checks import exercise
        server.worker = worker
        exercise(send, approve, requests, payloads, server, REPO, REV)
        import gallery_packs
        gallery_packs.exercise(send, approve, requests, payloads, server, REPO, REV)
        link = "https://fixture.invalid/desktop.bin"
        before = len(requests)
        send("direct", url=link, **controls, error="INVALID_INPUT")
        assert len(requests) == before
        direct_fields = dict(url=link, sha256=hashlib.sha256(body).hexdigest())
        waiting = send("direct", **direct_fields, limit=controls["limit"], between=closed)
        stop_waiting(waiting)
        before = len(requests)
        approve(waiting, error="PLAN_USED")
        assert send("savedhub") == {"empty": True}
        assert len(requests) == before
        plan = send("direct", **direct_fields, **controls)
        assert plan["plan_id"] != waiting["plan_id"] and plan["plan_hash"] != waiting["plan_hash"]
        assert all(plan["input"][k] == v for k, v in controls.items())
        assert link not in json.dumps(plan) and "/desktop.bin" not in payloads
        direct = check_saved(plan, approve(plan))
        assert direct["id"] != archived["id"]
        assert not list(staging.glob("web-*"))
        assert next((root / "Travel").rglob("files/desktop.bin")).read_bytes() == body
        # Two revisions share the same display name. Only the second has chat
        # inputs, so resolving by name instead of the receipt would be ambiguous.
        plan = send("hub", repo=REPO, revision=SECOND_REV, variant="gguf")
        chat = check_saved(plan, approve(plan), "missing_runtime")
        assert chat["name"] == archived["name"] and chat["id"] != archived["id"]
        assert payloads.count(chat_path) == 1
        # Extra files in a checkpoint tree must prevent its retirement.
        paused.mkdir(mode=0o700)
        unexpected = paused / "unrelated"
        unexpected.write_bytes(b"keep")
        plan = send("hub", **choice)
        reused = approve(plan)
        assert reused["operation_id"] != receipt["operation_id"]
        assert reused["model_id"] == receipt["model_id"]
        assert check_saved(plan, reused) == archived
        assert unexpected.read_bytes() == b"keep" and list(paused.rglob("data.part"))
        filtered_hub(send, approve, check_saved, root, server, active, other)
        assert all(auth is None for _, auth in requests)
        worker.stdin.close()
        assert worker.wait(timeout=10) == 0
    count = len(requests)
    # Closing and reopening the gallery never triggers an automatic check.
    # Share the CLI's setting and allow a completely offline revocation.
    local = dict(env, RELIQUARY_OFFLINE="1")
    def grants():
        result = subprocess.run(
            ["target/debug/rlq", "--json", "--vault", root / "Travel", "settings"],
            env=local, capture_output=True, check=True, timeout=15,
        )
        return json.loads(result.stdout)["data"]["source_alerts"]

    assert not grants()
    for enabled, before, after in [("on", "off", "on"), ("off", "on", "off")]:
        with subprocess.Popen(
            [binary], env=local, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
        ) as worker:
            assert send("list", drive=active)["offline"]
            assert send("sourcealerts") == dict(vault_id=active, state=before)
            plan = send("reviewalerts", enabled=enabled)
            assert plan["vault_id"] == active and plan["offline"] and not plan["network"]
            assert plan["disclosure"] == (enabled == "on")
            assert approve(plan)["vault_id"] == active
            assert send("sourcealerts") == dict(vault_id=active, state=after)
            worker.stdin.close()
            assert worker.wait(timeout=10) == 0
        assert grants() == ([active] if enabled == "on" else [])
        assert len(requests) == count
    pack = root / "shared" / "two.toml"
    expected_pack = tomllib.loads(pack.read_text())
    for entry in expected_pack["models"]:
        entry.setdefault("notes", None)
    offline_payloads = list(payloads)
    sequence = [
        dict(op="list", drive=active),
        dict(op="browse", order="recent"),
        dict(op="search", term="demo"),
        dict(op="repository", repo=REPO, revision="main"),
        dict(op="recommend", **pin),
        dict(op="helperdownload", drive=active, digest=helper["sha256"]),
        dict(op="alternative", url="https://fixture.invalid/file.bin", sha256="a" * 64,
             repo=REPO, revision=REV, path="file.bin"),
        dict(op="checksources"),
        dict(op="hub", drive=active, repo=filtered_repo, revision=REV,
             variant="archive", include="**.txt"),
        dict(op="direct", url=link, sha256=hashlib.sha256(body).hexdigest()),
        # Offline inspection stays local. Neither one entry nor the full
        # pack may resolve metadata, and a refused selection is consumed.
        dict(op="openpack", file=str(pack)),
        dict(op="reviewpack", index="2"),
        dict(op="reviewpack"),
        dict(op="openpack", file=str(pack)),
        dict(op="reviewpack"),
        dict(op="sourcehistory"),
    ]
    offline = subprocess.run(
        [binary],
        env=dict(env, RELIQUARY_OFFLINE="1"),
        input="".join(json.dumps(row) + "\n" for row in sequence),
        capture_output=True,
        text=True,
        check=True,
        timeout=15,
    )
    first, *rest, direct, opened, single, replay, reopened, batch, history = map(
        json.loads, offline.stdout.splitlines()
    )
    assert len(history["result"]) == 2
    assert first["result"]["offline"] and len(requests) == count
    assert payloads == offline_payloads
    assert opened["result"] == reopened["result"] == expected_pack
    assert direct["error"] == single["error"] == batch["error"] == "SOURCE_RESTRICTED"
    assert replay["error"] == "PLAN_CHANGED"
    assert len(rest) == 8 and all("error" in row for row in rest)
    assert rest[4]["error"] == rest[5]["error"] == "SOURCE_RESTRICTED"
    if "--native" in sys.argv:
        requests.clear()
        payloads.clear()
        server.native_selection = True
        focused = "--source-checks" in sys.argv
        # Keep the first approved Hub transfer outside its allowed hours
        # until WebKit stops it, even if this trial crosses midnight.
        start = datetime.datetime.now() + datetime.timedelta(hours=5)
        closed = start.strftime("%H:%M-") + (start + datetime.timedelta(hours=1)).strftime("%H:%M")
        subprocess.run(
            [sys.executable, "-B", "tests/gallery-smoke.py", str(root / "screens")],
            env={
                **os.environ,
                "RLQ_SOURCE_FOCUS": "1" if focused else "0",
                "RLQ_TEST_CLOSED_WINDOW": closed,
                "RLQ_TEST_DIRECT_SHA256": hashlib.sha256(body).hexdigest(),
                "RLQ_FIXTURE_PORT": env["RLQ_FIXTURE_PORT"],
                "RLQ_FIXTURE_CA": env["RLQ_FIXTURE_CA"],
            },
            check=True,
            timeout=180,
        )
        assert [path for path, _ in requests if path.startswith("/api/models?")] == [
            "/api/models?sort=downloads&limit=50",
            "/api/models?sort=lastModified&limit=50",
            "/api/models?search=demo&sort=downloads&limit=50",
            "/api/models?sort=downloads&limit=50",
        ]
        assert requests.count((metadata_path, None)) == (0 if focused else 1)
        assert requests.count((helper_path, None)) == (0 if focused else 1)
        assert payloads == [f"/{REPO}/resolve/{REV}/file.bin", "/desktop.bin"]
        assert all(auth is None for _, auth in requests)


with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(
    ("127.0.0.1", 0), Source
) as server:
    root = Path(tmp).resolve()
    server.socket = tls(root).wrap_socket(server.socket, server_side=True)
    server.native_selection = False
    server.changed_role = None
    server.selection_changed = False
    server.helper_drift = None
    server.pack_changed = False
    server.fixture_root = root
    server.source_restricted = False
    server.source_hold = threading.Event()
    server.source_started = threading.Event()
    server.source_resume = threading.Event()
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        trial(root, server)
    finally:
        server.shutdown()
if "--native-refresh" in sys.argv:
    print("Gallery native worker refresh checks passed over disposable local TLS.")
elif "--native-packs" in sys.argv:
    print("Gallery native pack checks passed over disposable local TLS.")
elif "--source-checks" in sys.argv:
    print("Gallery source checks and offline daily permissions passed. Large previews excluded.")
else:
    print("Gallery source search, snapshot, consent, cancellation and seal checks passed")
