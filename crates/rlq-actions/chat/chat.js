(async () => {
  let proof = "";
  let ticket = location.hash.slice(1);
  history.replaceState(null, "", "/");
  const el = id => document.getElementById(id);
  const messages = el("messages"), input = el("prompt"), send = el("send");
  const invalid = el("invalid");
  input.oninput = () => { invalid.hidden = true; };
  const enable = () => { input.disabled = send.disabled = false; input.focus(); };
  const stop = () => { el("failure").hidden = false; };
  const turns = [];
  // The host stores these pairs in a versioned JSON file capped at 2 MiB.
  const saveEnvelopeBytes = JSON.stringify({version:1, turns:[]}).length - 2;
  let active, authenticated = false, historyOn = false;
  const save = el("save");
  const resetSave = () => {
    save.disabled = true;
    el("save-limit").hidden = true;
    el("saved").hidden = el("review").hidden = el("unsaved").hidden = true;
  };
  const post = async (route, body, signal) => {
    const response = await fetch(route, {
      method: "POST", signal, body: JSON.stringify(body), redirect: "error",
      headers: {"Content-Type": "application/json", ...(proof ? {"X-Rlq-Page":proof} : {})}, cache: "no-store",
      mode: "same-origin", credentials: "same-origin", referrerPolicy: "no-referrer"
    });
    if (!response.ok) throw Error();
    return response;
  };
  const clear = () => {
    resetSave();
    active?.abort();
    active = undefined;
    turns.length = 0;
    messages.replaceChildren();
    input.value = "";
    invalid.hidden = true;
    el("limit").hidden = true;
    if (authenticated) enable();
  };
  el("clear").onclick = clear;
  el("close").onclick = async () => {
    if (el("close").disabled) return;
    authenticated = false;
    clear();
    el("close").disabled = input.disabled = send.disabled = el("clear").disabled = true;
    try {
      const response = await post("/chat/close", {});
      if (response.status !== 204) throw Error();
      el("closed").hidden = false;
    } catch { stop(); }
    finally { proof = ""; }
  };
  save.onclick = async () => {
    if (!authenticated || !historyOn || active || save.disabled || !turns.length) return;
    const request = active = new AbortController();
    const limited = send.disabled;
    el("close").disabled = save.disabled = send.disabled = input.disabled = el("clear").disabled = true;
    el("review").hidden = false;
    try {
      const response = await post("/chat/save", {turns}, request.signal);
      if (response.status !== 204) throw Error();
      if (request === active) el("saved").hidden = false;
    } catch {
      if (request === active) el("unsaved").hidden = false;
    } finally {
      if (request === active) {
        active = undefined;
        el("review").hidden = true;
        el("close").disabled = el("clear").disabled = false;
        if (!limited) enable();
      }
    }
  };
  globalThis.addEventListener?.("pagehide", () => { authenticated = false; proof = ""; clear(); });
  document.querySelector("form").onsubmit = async event => {
    event.preventDefault();
    if (send.disabled) return;
    const prompt = input.value;
    // Unicode mode matches lone surrogates but keeps valid pairs intact.
    if (prompt.length > 16384 || !prompt.trim() ||
        /[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069\ud800-\udfff]/u.test(prompt)) {
      invalid.hidden = false;
      input.focus();
      return;
    }
    invalid.hidden = true;
    resetSave();
    input.disabled = send.disabled = true;
    const request = active = new AbortController();
    input.value = "";
    const question = document.createElement("p"), answer = document.createElement("p");
    question.textContent = prompt;
    messages.append(question, answer);
    try {
      const response = await post("/chat/reply", turns.length ? {prompt, turns} : {prompt}, request.signal);
      if (response.headers.get("content-type") !== "text/plain; charset=utf-8") throw Error();
      // The listener fingerprints exact reply text. A leading U+FEFF is model
      // output here, so preserve it for the next prompt and for history review.
      const reader = response.body.pipeThrough(new TextDecoderStream("utf-8", {ignoreBOM:true, fatal:true})).getReader();
      let text = "";
      for (;;) {
        const {value, done} = await reader.read();
        if (request !== active) return;
        if (done) break;
        text += value;
        if (text.length > 1048576) { await reader.cancel(); throw Error(); }
        answer.append(document.createTextNode(value));
      }
      if (!text.trim()) throw Error();
      turns.push([prompt, text]);
      const historyBytes = new TextEncoder().encode(JSON.stringify(turns)).length;
      const tooLargeToSave = historyBytes + saveEnvelopeBytes > 2097152;
      save.disabled = !historyOn || tooLargeToSave;
      el("save-limit").hidden = !historyOn || !tooLargeToSave;
      if (turns.length >= 16 || historyBytes > 524288) {
        el("limit").hidden = false;
      } else enable();
    } catch {
      if (request === active) {
        authenticated = false;
        stop();
      }
    } finally {
      if (request === active) active = undefined;
    }
  };
  try {
    if (!/^[a-f0-9]{64}$/.test(ticket)) throw Error();
    const login = await post("/chat/session", {ticket});
    const page = login.headers.get("x-rlq-page");
    if (!/^[a-f0-9]{64}$/.test(page) || page === ticket) throw Error();
    proof = page;
    historyOn = login.headers.get("x-rlq-history") === "review";
    el("history").hidden = !historyOn;
    authenticated = true;
    el("close").disabled = false;
    enable();
  } catch { stop(); }
  finally { ticket = ""; }
})();
