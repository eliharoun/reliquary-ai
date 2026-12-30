import {readFileSync} from "node:fs";
import vm from "node:vm";
import assert from "node:assert/strict";
const bodies=[], events = [], elements = {send:{disabled:true}, prompt:{focus(){}}, clear:{}, failure:{hidden:true}, limit:{hidden:true}, messages:{replaceChildren(){this.nodes=[];},append(...nodes){this.nodes=nodes}}};
for (const id of ["close","closed","history","save","saved","review","unsaved","invalid"]) elements[id]={hidden:true,disabled:true};
const form = {};
const hostile = "<img src=x onerror=alert(1)>";
await vm.runInNewContext(readFileSync("crates/rlq-actions/chat/chat.js","utf8"),{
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
      return new Response(null,{status:204,headers:{"x-rlq-page":"b".repeat(64)}});
    }
    assert.equal(opts.headers["X-Rlq-Page"],"b".repeat(64));
    assert(!opts.body.includes("b".repeat(64)));
    if(url==="/chat/close")return new Response(null,{status:204});
    if(url==="/chat/reply"){
      bodies.push(JSON.parse(opts.body));
      if(bodies.at(-1).prompt==="pause"){
        return await new Promise((resolve,reject)=>opts.signal.addEventListener("abort",()=>reject(Error())));
      }
    }
    return new Response(hostile,{headers:{"content-type":"text/plain; charset=utf-8"}});
  }
});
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
