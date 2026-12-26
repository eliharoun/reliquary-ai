(async () => {
  let ticket = location.hash.slice(1);
  history.replaceState(null, "", "/");
  const el = id => document.getElementById(id);
  const messages = el("messages"), input = el("prompt"), send = el("send");
  const enable = () => { input.disabled = send.disabled = false; input.focus(); };
  const stop = () => { el("failure").hidden = false; };
  const turns = [];
  let active, authenticated = false;
  const post = async (route, body, signal) => {
    const response = await fetch(route, {
      method: "POST", signal, body: JSON.stringify(body), redirect: "error",
      headers: {"Content-Type": "application/json"}, cache: "no-store",
      mode: "same-origin", credentials: "same-origin", referrerPolicy: "no-referrer"
    });
    if (!response.ok) throw Error();
    return response;
  };
  const clear = () => {
    active?.abort();
    active = undefined;
    turns.length = 0;
    messages.replaceChildren();
    input.value = "";
    el("limit").hidden = true;
    if (authenticated) enable();
  };
  el("clear").onclick = clear;
  globalThis.addEventListener?.("pagehide", clear);
  document.querySelector("form").onsubmit = async event => {
    event.preventDefault();
    if (send.disabled || !input.value.trim()) return;
    input.disabled = send.disabled = true;
    const request = active = new AbortController();
    const prompt = input.value;
    input.value = "";
    const question = document.createElement("p"), answer = document.createElement("p");
    question.textContent = prompt;
    messages.append(question, answer);
    try {
      const response = await post("/chat/reply", turns.length ? {prompt, turns} : {prompt}, request.signal);
      if (response.headers.get("content-type") !== "text/plain; charset=utf-8") throw Error();
      const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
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
      if (turns.length >= 16 || new TextEncoder().encode(JSON.stringify(turns)).length > 524288) {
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
    await post("/chat/session", {ticket});
    authenticated = true;
    enable();
  } catch { stop(); }
  finally { ticket = ""; }
})();
