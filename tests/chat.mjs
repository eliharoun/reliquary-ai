import {readFileSync} from "node:fs";
import vm from "node:vm";
import assert from "node:assert/strict";
const events = [], elements = {send:{disabled:true}, prompt:{focus(){}}, clear:{}, messages:{append(...nodes){this.nodes=nodes}}};
const form = {};
const hostile = "<img src=x onerror=alert(1)>";
await vm.runInNewContext(readFileSync("crates/rlq-actions/chat/chat.js","utf8"),{
  TextDecoderStream,location:{hash:"#"+'a'.repeat(64)},
  history:{replaceState(a,b,url){ events.push(url); }},
  document:{getElementById:k=>elements[k],querySelector:()=>form,createTextNode:t=>({text:t}),
    createElement:()=>({append(node){this.node=node;}})},
  fetch:async (url,opts)=>{
    events.push(url);
    assert.equal(opts.mode,"same-origin");
    assert.equal(opts.redirect,"error");
    if(url==="/chat/reply") assert.deepEqual(JSON.parse(opts.body),{prompt:hostile});
    return new Response(hostile,{headers:{"content-type":"text/plain; charset=utf-8"}});
  }
});
elements.prompt.value=hostile;
await form.onsubmit({preventDefault(){}});
assert.deepEqual(events,["/","/chat/session","/chat/reply"]);
assert.equal(elements.messages.nodes[0].textContent,hostile);
assert.equal(elements.messages.nodes[1].node.text,hostile);
