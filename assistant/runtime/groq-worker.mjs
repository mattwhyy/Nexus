// No SDK installation or OAuth required. Key is DPAPI encrypted on this PC.
import {runGroq,groqRound,MODELS} from './groq-turn.mjs';
import {NexusTurnError} from './nexus-turn.mjs';
import {spawn} from 'node:child_process';
import {join,isAbsolute} from 'node:path';
import {readFile,unlink} from 'node:fs/promises';
import {createInterface} from 'node:readline';
const root=process.env.LOCALAPPDATA;
if(process.platform!=='win32'||!root||!isAbsolute(root))throw Error('Windows profile required.');
const file=join(root,'Nexus','assistant-auth','groq-key.dpapi');
const ps=join(process.env.SystemRoot??'C:\\Windows','System32','WindowsPowerShell','v1.0','powershell.exe');
const send=v=>process.stdout.write(JSON.stringify(v)+'\n');
const abort=new AbortController();let pending,started=false;
async function key(signal){
 const sealed=await readFile(file,'utf8').catch(()=>null);
 if(!sealed||sealed.length>32768)return null;
 return new Promise((resolve,reject)=>{
  const script="$ErrorActionPreference='Stop'; $s=ConvertTo-SecureString ([Console]::In.ReadToEnd().Trim()); $p=[Runtime.InteropServices.Marshal]::SecureStringToBSTR($s); try {[Console]::Write([Runtime.InteropServices.Marshal]::PtrToStringBSTR($p))} finally {[Runtime.InteropServices.Marshal]::ZeroFreeBSTR($p)}";
  const c=spawn(ps,['-NoLogo','-NoProfile','-NonInteractive','-EncodedCommand',Buffer.from(script,'utf16le').toString('base64')],{windowsHide:true,stdio:['pipe','pipe','ignore'],signal});
  let text='';const timer=setTimeout(()=>c.kill(),10000);
  c.stdout.on('data',v=>{text+=v.toString('utf8');if(text.length>4096)c.kill()});c.stdin.on('error',()=>{});
  c.on('error',()=>{clearTimeout(timer);reject(new NexusTurnError('key','Could not read the local Groq key.'))});
  c.on('close',code=>{clearTimeout(timer);resolve(code===0&&/^gsk_[A-Za-z0-9_-]+$/.test(text)?text:null)});
  c.stdin.end(sealed);
 });
}
function execute(call,signal){return new Promise((resolve,reject)=>{
 signal?.throwIfAborted();if(pending)throw Error('Action already running.');
 const cleanup=()=>{clearTimeout(timer);signal?.removeEventListener('abort',cancel);pending=undefined};
 const cancel=()=>{cleanup();reject(new NexusTurnError('cancelled','Request cancelled. Check Nexus.'))};
 const timer=setTimeout(()=>{cleanup();reject(new NexusTurnError('timeout','Action result unknown. Check Nexus.'))},45000);
 pending={id:call.call_id,complete:v=>{cleanup();resolve(v)}};signal?.addEventListener('abort',cancel,{once:true});send({type:'tool',...call});
});}
async function request(req){
 const signal=AbortSignal.any([abort.signal,AbortSignal.timeout(180000)]);
 if(req.op==='disconnect'){await unlink(file).catch(e=>{if(e.code!=='ENOENT')throw e});return{status:'disconnected',sharing:false}}
 const token=await key(signal);
 if(req.op==='session')return{status:token?'connected':'disconnected',sharing:Boolean(token),identity:{name:'Groq'},...(!token?{error:{message:'Connect a Groq Free-plan API key.'}}:{})};
 if(!token)throw new NexusTurnError('key','Connect a Groq Free-plan API key first.');
 if(req.op==='models')return MODELS;
 if(req.op==='turn')return runGroq(req,{round:(body,s,delta)=>groqRound(token,body,s,delta,quota=>send({type:'quota',quota})),execute,signal,onDelta:text=>send({type:'delta',text})});
 throw new NexusTurnError('operation','Unsupported Groq operation.');
}
const rl=createInterface({input:process.stdin,crlfDelay:Infinity,terminal:false});
rl.on('line',line=>{
 if(Buffer.byteLength(line)>25*1024*1024){abort.abort();rl.close();return;}
 let req;try{req=JSON.parse(line)}catch{abort.abort();rl.close();return;}
 if(req?.type==='cancel'){abort.abort();return}
 if(started){if(req?.type==='tool_result'&&pending&&req.call_id===pending.id)pending.complete(req.result);return}
 started=true;request(req??{}).then(result=>send({type:'done',result})).catch(e=>send({type:'error',message:e instanceof NexusTurnError?e.message:'Groq operation failed. Check connection and key.'})).finally(()=>{rl.close();process.stdin.pause()});
});
rl.on('close',()=>abort.abort());
