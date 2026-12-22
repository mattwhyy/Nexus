// Private stdio worker. No paid API key or browser chat fallback.
import {createChatGPT,ChatGPTError} from './index.js';
import {NexusTurnError} from './nexus-turn.mjs';
import {spawn} from 'node:child_process';
import {join,isAbsolute} from 'node:path';
import {createInterface} from 'node:readline';
const send=v=>process.stdout.write(JSON.stringify(v)+'\n');
const root=process.env.LOCALAPPDATA;
if(process.platform!=='win32'||!root||!isAbsolute(root))throw Error('Local Windows profile required.');
const ps=join(process.env.SystemRoot??'C:\\Windows','System32','WindowsPowerShell','v1.0','powershell.exe');
const env=Object.fromEntries(Object.entries(process.env).filter(([k])=>!/^OPENAI_|^ACCESS_TOKEN$|^NODE_OPTIONS$|^NODE_PATH$/i.test(k)));
function powerShell(script,input,signal){return new Promise((resolve,reject)=>{
  const child=spawn(ps,['-NoLogo','-NoProfile','-NonInteractive','-EncodedCommand',Buffer.from(script,'utf16le').toString('base64')],{windowsHide:true,stdio:['pipe','pipe','ignore'],env,signal});
  const timer=setTimeout(()=>child.kill(),15000),parts=[];let total=0;
  child.stdout.on('data',v=>{total+=v.length;if(total>4*1024*1024)child.kill();else parts.push(v);});
  child.on('error',()=>{clearTimeout(timer);reject(Error('Local Windows operation failed.'));});child.stdin.on('error',()=>{});
  child.on('close',code=>{clearTimeout(timer);if(code===0)resolve(Buffer.concat(parts).toString('utf8').trim());else reject(Error('Local Windows operation failed.'));});child.stdin.end(input);
});}
const dpapi=(op,bytes)=>powerShell("$ErrorActionPreference='Stop'; Add-Type -AssemblyName System.Security; $b=[Convert]::FromBase64String([Console]::In.ReadToEnd()); $v=[Security.Cryptography.ProtectedData]::"+op+"($b,$null,[Security.Cryptography.DataProtectionScope]::CurrentUser); [Console]::Write([Convert]::ToBase64String($v))",Buffer.from(bytes).toString('base64')).then(s=>Buffer.from(s,'base64'));
const credentialEncryption={id:'nexus-windows-dpapi-v1',isAvailable:()=>process.platform==='win32',encrypt:text=>dpapi('Protect',Buffer.from(text,'utf8')),decrypt:async bytes=>(await dpapi('Unprotect',bytes)).toString('utf8')};
const chatgpt=createChatGPT({appName:'Nexus',appId:'nexus-assistant',redirectPort:0,sendHostId:true,storageDir:join(root,'Nexus','assistant-auth'),credentialEncryption,openBrowser:async url=>{
  const target=new URL(url);if(target.origin!=='https://auth.openai.com'||target.username||target.password)throw Error('Unexpected authorization destination.');
  await powerShell("$ErrorActionPreference='Stop'; $url=[Console]::In.ReadToEnd(); Start-Process -FilePath $url",target.href);
}});
const abort=new AbortController();let pending,started=false;
const rl=createInterface({input:process.stdin,crlfDelay:Infinity,terminal:false});
const summary=s=>({status:s.status,sharing:s.sharing,identity:s.identity,error:s.error});
const models=async signal=>(await chatgpt.listModels({signal})).filter(m=>!/astra|codex/i.test(m.slug+' '+m.displayName));
function execute(call,signal){return new Promise((resolve,reject)=>{
  signal?.throwIfAborted();if(pending)throw Error('Action already running.');
  const cleanup=()=>{clearTimeout(timer);signal?.removeEventListener('abort',cancel);pending=undefined;};
  const cancel=()=>{cleanup();reject(new NexusTurnError('cancelled','Request cancelled. Check Nexus before repeating an action.'));};
  const timer=setTimeout(()=>{cleanup();reject(new NexusTurnError('tool_timeout','Action result unknown. Check Nexus.'));},45000);
  pending={id:call.call_id,complete:v=>{cleanup();resolve(v);}};signal?.addEventListener('abort',cancel,{once:true});send({type:'tool',...call});
});}
async function request(req){
 const signal=AbortSignal.any([abort.signal,AbortSignal.timeout(req.op==='sign_in'?600000:180000)]);
 switch(req.op){
 case 'session':return summary(await chatgpt.getSession());
 case 'sign_in':return summary(await chatgpt.signIn({signal,reconsent:req.reconsent===true}));
 case 'disconnect':return summary(await chatgpt.disconnect());
 case 'models':return await models(signal);
 case 'turn':{
  if(!(await chatgpt.getSession()).sharing)throw new NexusTurnError('sharing_required','Sign in and allow ChatGPT plan usage.');
  if(!(await models(signal)).some(m=>m.slug===req.model))throw new NexusTurnError('model_not_available','Select an eligible non-Astra model.');
  return await chatgpt.nexusTurn({model:req.model,messages:req.messages,tools:req.tools,signal,execute,onDelta:text=>send({type:'delta',text})});
 }
 default:throw new NexusTurnError('invalid_request','Unsupported assistant operation.');
 }
}
rl.on('line',line=>{
 if(Buffer.byteLength(line)>25*1024*1024){abort.abort();rl.close();return;}
 let req;try{req=JSON.parse(line);}catch{abort.abort();rl.close();return;}
 if(req?.type==='cancel'){abort.abort();chatgpt.cancelSignIn();return;}
 if(started){if(req?.type==='tool_result'&&pending&&req.call_id===pending.id)pending.complete(req.result);return;}
 started=true;request(req??{}).then(result=>send({type:'done',result})).catch(e=>{
  const known=e instanceof ChatGPTError||e instanceof NexusTurnError;
  send({type:'error',code:known?e.code:'connection_error',message:known?e.message:'Local ChatGPT operation failed. Check sign-in and connection.'});
 }).finally(()=>{rl.close();process.stdin.pause();});
});
rl.on('close',()=>abort.abort());
