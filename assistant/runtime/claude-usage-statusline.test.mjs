import {test} from 'node:test';
import assert from 'node:assert/strict';
import {selectUsage,localPath} from './claude-usage-statusline.mjs';
test('exports quota fields only and never session data',()=>{
 const data={session_id:'private',token:'secret',rate_limits:{five_hour:{used_percentage:23.5,resets_at:1234,other:'secret'},seven_day:{used_percentage:150}}};
 assert.deepEqual(selectUsage(data,100),{version:1,observed:100,rate_limits:{five_hour:{used_percentage:23.5,resets_at:1234}}});
 assert.deepEqual(selectUsage({},100).rate_limits,{});
 assert.equal(localPath('C:\\data\\usage.json'),true);
 assert.equal(localPath('\\\\server\\share\\usage.json'),false);
});
