import {test} from 'node:test';
import assert from 'node:assert/strict';
import {prepare,runGroq,groqRound,readRateLimits} from './groq-turn.mjs';
const req={model:'qwen/qwen3.8-27b',messages:[{role:'user',content:'hi'}],tools:[{type:'namespace',name:'nexus',tools:[{type:'function',name:'start_timer',description:'Timer',parameters:{type:'object'}},{type:'function',name:'get_local_time'}]}]};
const answer={data:{choices:[{finish_reason:'stop',message:{content:'Hello'}}],usage:{total_tokens:300}},remaining:99};
const call={id:'a',type:'function',function:{name:'start_timer',arguments:'{"minutes":5}'}};
const action={data:{choices:[{finish_reason:'tool_calls',message:{tool_calls:[call]}}],usage:{total_tokens:500}},remaining:98};
test('plain text costs one request; reasoning disabled',async()=>{let n=0;const r=await runGroq(req,{round:async b=>{n++;assert.equal(b.reasoning_effort,'none');assert.equal(b.max_completion_tokens,1024);return answer},execute:()=>assert.fail()});assert.equal(n,1);assert.equal(r.tokens,300);assert.equal(r.remaining,99)});
test('tool result round and count',async()=>{let n=0,k=0;const r=await runGroq(req,{round:async b=>{if(!n++)return action;assert.equal(b.messages.at(-1).role,'tool');return answer},execute:async c=>{k++;assert.equal(c.namespace,'nexus');return{ok:true}}});assert.equal(k,1);assert.equal(r.requests,2);assert.equal(r.tokens,800)});
test('unknown or duplicate calls rejected',async()=>{for(const calls of [[call,call],[{...call,function:{name:'shell',arguments:'{}'}}]])await assert.rejects(runGroq(req,{round:async()=>({data:{choices:[{finish_reason:'tool_calls',message:{tool_calls:calls}}]}}),execute:()=>assert.fail()}))});
test('historical images omitted; latest image supported only on Qwen',()=>{const image={role:'user',content:[{type:'input_text',text:'Explain'},{type:'input_image',image_url:'data:image/png;base64,AAAA'}]};const p=prepare({...req,messages:[image,{role:'assistant',content:'OK'},...req.messages]});assert(!JSON.stringify(p).includes('base64'));assert.equal(prepare({...req,messages:[image]}).messages.at(-1).content[1].type,'image_url');assert.throws(()=>prepare({...req,model:'openai/gpt-oss-120b',messages:[image]}))});
test('rate limit stops without fallback',async()=>{let n=0;await assert.rejects(runGroq(req,{round:async()=>{n++;throw Error('429')},execute:()=>assert.fail()}));assert.equal(n,1)});
test('HTTP 429 and endpoint',async()=>{const old=globalThis.fetch;try{globalThis.fetch=async(url,options)=>{assert.equal(url,'https://api.groq.com/openai/v1/chat/completions');assert.equal(options.redirect,'error');return new Response('',{status:429})};await assert.rejects(groqRound('mock',{},undefined),/limit reached/)}finally{globalThis.fetch=old}});
test('truncated action never executed',async()=>{await assert.rejects(runGroq(req,{round:async()=>({data:{choices:[{finish_reason:'length',message:{tool_calls:[call]}}]}}),execute:()=>assert.fail()}))});

test('explicit action requires a tool; ordinary question does not',async()=>{
 const actionReq={...req,messages:[{role:'user',content:'Actually create those three reminders in my Nexus calendar.'}]};
 const r=await runGroq(actionReq,{round:async b=>{assert.equal(b.tool_choice,'required');assert.equal(b.parallel_tool_calls,true);return answer},execute:()=>assert.fail()});
 assert.match(r.text,/No Nexus action was executed/);
 await runGroq(req,{round:async b=>{assert.equal(b.tool_choice,'auto');return answer},execute:()=>assert.fail()});
});
test('clarification is a local no-op and costs only one request',async()=>{
 const r=await runGroq({...req,messages:[{role:'user',content:'Set a timer'}]},{round:async b=>{
 assert.equal(b.tool_choice,'required');
 return {data:{choices:[{finish_reason:'tool_calls',message:{tool_calls:[{id:'q',type:'function',function:{name:'ask_for_details',arguments:'{"question":"How many minutes?"}'}}]}}]}};
 },execute:()=>assert.fail()});
 assert.equal(r.text,'How many minutes?');assert.equal(r.requests,1);assert.equal(r.toolCalls,0);
});
test('parallel distinct actions execute once each',async()=>{
 let n=0,k=0;const r=await runGroq({...req,messages:[{role:'user',content:'Start a timer'}]},{round:async b=>{if(!n++)return {data:{choices:[{finish_reason:'tool_calls',message:{tool_calls:[call,{...call,id:'b'}]}}]}};assert.equal(b.tool_choice,'auto');return answer},execute:async()=>{k++;return{ok:true}}});assert.equal(k,2);assert.equal(r.requests,2);
});

test('streamed tool arguments are assembled only after completion',async()=>{
 const old=globalThis.fetch;
 try{
  const events=[{choices:[{delta:{tool_calls:[{index:0,id:'a',type:'function',function:{name:'start_timer',arguments:'{"min'}}]}}]},
  {choices:[{delta:{tool_calls:[{index:0,function:{arguments:'utes":5}'}}]},finish_reason:'tool_calls'}]},
  {choices:[],usage:{total_tokens:50}}];
  globalThis.fetch=async(url,o)=>{assert.equal(JSON.parse(o.body).stream,true);return new Response(events.map(e=>'data: '+JSON.stringify(e)+'\n\n').join('')+'data: [DONE]\n\n',{headers:{'x-ratelimit-remaining-requests':'99'}})};
  const r=await groqRound('mock',{},undefined);assert.equal(r.data.choices[0].message.tool_calls[0].function.arguments,'{"minutes":5}');assert.equal(r.data.usage.total_tokens,50);
  globalThis.fetch=async()=>new Response('data: '+JSON.stringify(events[0])+'\n\n');
  await assert.rejects(groqRound('mock',{},undefined),/interrupted/);
 }finally{globalThis.fetch=old;}
});

test('quota snapshots distinguish daily requests from minute tokens',()=>{
 const q=readRateLimits(new Headers({'x-ratelimit-limit-requests':'100','x-ratelimit-remaining-requests':'87','x-ratelimit-reset-requests':'2m59.56s','x-ratelimit-limit-tokens':'8000','x-ratelimit-remaining-tokens':'4200','x-ratelimit-reset-tokens':'7.66s'}));
 assert.deepEqual(q.requests,{limit:100,remaining:87,resetMs:179560});
 assert.deepEqual(q.tokens,{limit:8000,remaining:4200,resetMs:7660});
 assert.equal(readRateLimits(new Headers({'x-ratelimit-limit-tokens':'10','x-ratelimit-remaining-tokens':'11'})).tokens,null);
 assert.equal(readRateLimits(new Headers()).requests,null);
});
test('429 publishes the quota without retrying',async()=>{
 const old=globalThis.fetch;
 try{
  let calls=0;const snapshots=[];
  globalThis.fetch=async()=>{calls++;return new Response('',{status:429,headers:{'x-ratelimit-limit-requests':'100','x-ratelimit-remaining-requests':'0','x-ratelimit-reset-requests':'1h','retry-after':'30'}})};
  await assert.rejects(groqRound('mock',{},undefined,()=>{},q=>snapshots.push(q)),/limit reached/);
  assert.equal(calls,1);assert.equal(snapshots.length,1);assert.equal(snapshots[0].requests.remaining,0);assert.equal(snapshots[0].retryAfter,30);
 }finally{globalThis.fetch=old}
});
