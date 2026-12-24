"""Explicit anonymous Hub check, separate from offline tests. Never log redirect URLs."""
import http.client
import json
import re
import ssl
import urllib.parse

HOST = "huggingface.co"
REPO = "sentence-transformers/all-MiniLM-L6-v2"
ctx = ssl.create_default_context()


def get(path, limit, ranged=False):
    host = HOST
    hops = []
    for _ in range(6):
        con = http.client.HTTPSConnection(host, timeout=15, context=ctx)
        try:
            headers = {"Accept-Encoding": "identity"}
            if ranged:
                headers["Range"] = "bytes=0-15"
            con.request("GET", path, headers=headers)
            response = con.getresponse()
            code = response.status
            error = response.getheader("X-Error-Code")
            if code in (401, 403, 451) or error == "GatedRepo":
                raise SystemExit(f"restricted {code}")
            hops.append({"status": code, "host": host})
            if code in (301, 302, 303, 307, 308):
                url = urllib.parse.urlsplit(urllib.parse.urljoin("https://"+host+path, response.getheader("Location")))
                if url.scheme != "https" or url.username or url.port or url.hostname not in (HOST, "cas-bridge.xethub.hf.co", "cdn-lfs.huggingface.co"):
                    raise SystemExit("unapproved redirect")
                host = url.hostname
                path = urllib.parse.urlunsplit(("", "", url.path, url.query, ""))
                continue
            out = {"hops": hops, "validator": bool(response.getheader("ETag")),
                   "range": response.getheader("Content-Range"),
                   "error": error if error in ("EntryNotFound", "RevisionNotFound") else None}
            data = response.read(limit + 1)
            if len(data) > limit:
                raise SystemExit(f"limit status {code}")
            return out, data
        finally:
            con.close()
    raise SystemExit("redirect limit")


def probe():
    result, body = get(f"/api/models/{REPO}/revision/main?blobs=true", 2**20)
    data = json.loads(body)
    sha = data["sha"]
    if not re.fullmatch("[a-f0-9]{40}", sha) or data.get("gated") is not False:
        raise SystemExit("restricted or unpinned")
    names = ("config.json", "model.safetensors")
    siblings = [s for s in data["siblings"] if s["rfilename"] in names]
    print(json.dumps({"revision": result, "sha": sha, "gated": data["gated"],
                      "license": data.get("cardData", {}).get("license"),
                      "siblings": siblings}), flush=True)
    result, body = get("/api/models?search=MiniLM&filter=gguf&sort=downloads&limit=50", 2**20)
    print(json.dumps({"search": result, "count": len(json.loads(body))}), flush=True)
    result, body = get(f"/{REPO}/resolve/{sha}/config.json", 4096, True)
    print(json.dumps({"config": result, "bytes": len(body)}), flush=True)
    result, _ = get(f"/{REPO}/resolve/{sha}/rlq-probe-missing.txt", 4096)
    print(json.dumps({"missing": result}), flush=True)


if __name__ == "__main__":
    probe()
