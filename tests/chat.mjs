import {readFileSync} from "node:fs";
import vm from "node:vm";
import assert from "node:assert/strict";
const bodies=[], events = [], elements = {send:{disabled:true}, prompt:{focus(){}}, clear:{}, failure:{hidden:true}, limit:{hidden:true}, messages:{replaceChildren(){this.nodes=[];},append(...nodes){this.nodes=nodes}}};
for (const id of ["close","closed","history","save","saved","review","unsaved","invalid","save-limit"]) elements[id]={hidden:true,disabled:true};
const form = {};
const hostile = "<img src=x onerror=alert(1)>";
let reply=hostile;
const saves=[];
const start=review=>vm.runInNewContext(readFileSync("crates/rlq-actions/chat/chat.js","utf8"),{
  AbortController,TextEncoder,TextDecoderStream,location:{hash:"#"+'a'.repeat(64)},
  history:{replaceState(a,b,url){ events.push(url); }},
  document:{getElementById:k=>elements[k],querySelector:()=>form,createTextNode:t=>({text:t}),
    createElement:()=>({append(node){this.node=node;}})},
  fetch:async (url,opts)=>{
    events.push(url);
    assert.equal(opts.mode,"same-origin");
    assert.equal(opts.redirect,"error");
    if(url==="/chat/session"){
      assert.equal(opts.headers["X-Rlq-Page"],undefined);
      return new Response(null,{status:204,headers:{"x-rlq-page":"b".repeat(64),...(review?{"x-rlq-history":"review"}:{})}});
    }
    assert.equal(opts.headers["X-Rlq-Page"],"b".repeat(64));
    assert(!opts.body.includes("b".repeat(64)));
    if(url==="/chat/close")return new Response(null,{status:204});
    if(url==="/chat/save"){
      saves.push(JSON.parse(opts.body));
      return new Response(null,{status:204});
    }
    if(url==="/chat/reply"){
      bodies.push(JSON.parse(opts.body));
      if(bodies.at(-1).prompt==="pause"){
        return await new Promise((resolve,reject)=>opts.signal.addEventListener("abort",()=>reject(Error())));
      }
    }
    return new Response(reply,{headers:{"content-type":"text/plain; charset=utf-8"}});
  }
});
await start(false);
elements.prompt.value=hostile;
await form.onsubmit({preventDefault(){}});
assert.deepEqual(events,["/","/chat/session","/chat/reply"]);
assert.equal(elements.messages.nodes[0].textContent,hostile);
assert.equal(elements.messages.nodes[1].node.text,hostile);

const submit=async prompt=>{
  elements.prompt.value=prompt;
  await form.onsubmit({preventDefault(){}});
};
assert.equal(elements.history.hidden,true);
assert.equal(elements.save.disabled,true);
await elements.save.onclick();
assert.equal(events.includes("/chat/save"),false);
assert.deepEqual(bodies[0],{prompt:hostile});
const previous=elements.messages.nodes;
const invalid=[" ", "\n\t", "\ud800", "\udfff", "😀".repeat(8192)+"a"];
for(const [lo,hi] of [[0,8],[11,31],[127,159],[0x61c,0x61c],[0x200e,0x200f],[0x2028,0x202e],[0x2066,0x2069]])
  for(let i=lo;i<=hi;i++)invalid.push("a"+String.fromCharCode(i)+"b");
for(const text of invalid){
  await submit(text);
  assert.equal(elements.invalid.hidden,false);
  assert.equal(elements.prompt.value,text);
  assert.equal(elements.messages.nodes,previous);
  assert.equal(elements.failure.hidden,true);
  assert.equal(elements.send.disabled,false);
  assert.equal(elements.prompt.disabled,false);
  assert.equal(events.length,3);
}
elements.prompt.oninput();
assert.equal(elements.invalid.hidden,true);
await submit("next");
assert.deepEqual(bodies[1],{prompt:"next",turns:[[hostile,hostile]]});
const boundary="😀".repeat(8191)+"\n\t";
await submit(boundary);
assert.equal(bodies[2].prompt,boundary);
const active=submit("pause");
elements.clear.onclick();
await active;
assert.equal(elements.failure.hidden,true);
assert.equal(elements.send.disabled,false);
await submit("bad\0draft");
elements.clear.onclick();
assert.equal(elements.invalid.hidden,true);
assert.equal(elements.prompt.value,"");
await submit("new");
assert.deepEqual(bodies.at(-1),{prompt:"new"});
for(let i=0;i<15;i++)await submit("sample");
assert.equal(elements.limit.hidden,false);
assert.equal(elements.send.disabled,true);
elements.clear.onclick();
assert.equal(elements.limit.hidden,true);
assert.equal(elements.send.disabled,false);
await elements.close.onclick();
assert.equal(events.at(-1),"/chat/close");
assert.equal(elements.send.disabled,true);
assert.equal(elements.closed.hidden,false);
assert.equal(elements.failure.hidden,true);

// The listener fingerprints the exact UTF-8 reply, including any leading U+FEFF.
await start(true);
elements.clear.onclick();
assert.equal(elements.history.hidden,false);
const prompt="hello";
const prefix="\ufeff🧪";
reply=prefix+"x".repeat(524288-Buffer.byteLength(JSON.stringify([[prompt,prefix]])));
await submit(prompt);
assert.equal(elements.messages.nodes[1].node.text.startsWith(prefix),true);
assert.equal(elements.send.disabled,false);
const first=reply;
reply="done";
await submit("next");
assert.deepEqual(bodies.at(-1).turns,[[prompt,first]]);
assert.equal(elements.limit.hidden,false);
assert.equal(elements.send.disabled,true);
assert.equal(elements.save.disabled,false);
const before=events.length;
await submit("unsent draft");
assert.equal(events.length,before);
await elements.save.onclick();
assert.equal(elements.saved.hidden,false);
assert.equal(elements.prompt.value,"unsent draft");
assert.equal(elements.prompt.disabled,true);
assert.equal(elements.send.disabled,true);
assert.deepEqual(saves,[{turns:[[prompt,first],["next",reply]]}]);

// A legal 1 MiB response can exceed the 2 MiB transcript cap after JSON escaping.
for(const extra of [0,1]){
  elements.clear.onclick();
  assert.equal(elements["save-limit"].hidden,true);
  assert.equal(elements.send.disabled,false);
  const room=2097152+extra-Buffer.byteLength(JSON.stringify({version:1,turns:[[prompt,""]]}));
  reply='"'.repeat(Math.floor(room/2))+"x".repeat(room%2);
  await submit(prompt);
  assert.equal(elements.limit.hidden,false);
  assert.equal(elements["save-limit"].hidden,extra===0);
  assert.equal(elements.save.disabled,extra===1);
  await elements.save.onclick();
  assert.equal(saves.length,2);
  assert.equal(elements.unsaved.hidden,true);
  assert.equal(elements.messages.nodes[1].node.text.length,reply.length);
}
await elements.close.onclick();
assert.equal(elements["save-limit"].hidden,true);
