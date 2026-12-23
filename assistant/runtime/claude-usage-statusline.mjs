// Optional Claude Code status line. Explicit setup only. Persist numeric
// quotas, never session IDs, prompts, credentials, paths or model identity.
import fs from 'node:fs';
import path from 'node:path';
export function selectUsage(data,observed=Math.floor(Date.now()/1000)){
  const rate_limits={};
  for(const key of ['five_hour','seven_day']){
    const v=data?.rate_limits?.[key];
    if(typeof v?.used_percentage!=='number'||!Number.isFinite(v.used_percentage)||v.used_percentage<0||v.used_percentage>100)continue;
    rate_limits[key]={used_percentage:v.used_percentage};
    if(Number.isSafeInteger(v.resets_at)&&v.resets_at>0)rate_limits[key].resets_at=v.resets_at;
  }
  return {version:1,observed,rate_limits};
}
export function localPath(p){return typeof p==='string'&&/^[a-z]:[\\/]/i.test(p)&&!p.includes('\0')}
if(process.argv[1]&&path.basename(process.argv[1])==='claude-usage-statusline.mjs'){
  try{
    let size=0;const chunks=[];
    for await(const c of process.stdin){size+=c.length;if(size>256*1024)throw Error('Oversized status');chunks.push(c)}
    const usage=selectUsage(JSON.parse(Buffer.concat(chunks).toString('utf8')));
    const target=process.env.NEXUS_CLAUDE_USAGE_FILE;
    if(localPath(target)){
      const dir=fs.realpathSync(path.dirname(target));
      if(!localPath(dir))throw Error('Nonlocal export directory');
      const file=path.join(dir,path.basename(target));
      const temp=file+'.'+process.pid+'.tmp';
      try{fs.writeFileSync(temp,JSON.stringify(usage),{flag:'wx',mode:0o600});fs.renameSync(temp,file)}
      finally{try{fs.unlinkSync(temp)}catch{}}
    }
    const parts=Object.entries(usage.rate_limits).map(([k,v])=>(k==='five_hour'?'5h':'7d')+': '+Math.round(v.used_percentage)+'% used');
    console.log(parts.join(' | ')||'Usage not reported');
  }catch{console.log('Usage unavailable')}
}
