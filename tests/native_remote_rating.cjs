const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
(async () => {
 for (const file of ['static/app.js', 'static/remote.js']) {
  const source = fs.readFileSync(file, 'utf8');
  const fn = source.slice(source.indexOf('function submitSongRating('), source.indexOf('function ratingItemUrl('));
  let resolve, calls = 0, errors = 0, payload;
  const state = {ratingSubmittedKeys:new Set(),ratingPendingKeys:new Set(),ratingQueuedKeys:new Set(),ratingSavedScores:new Map(),ratingPromptSeenPlayIds:new Set(), pendingAutoRatings:new Map(),autoRatingFlushQueue:[],data:{}};
  const button = {disabled:false, attrs:{},setAttribute(k,v){this.attrs[k]=v;},removeAttribute(k){delete this.attrs[k];}};
  const context = {state, console:{warn(){}}, ratingLog(){}, ratingSubmissionUserName:()=>'Alice',
    ratingSubmissionPlayId:()=> 'played', ratingSubmissionKey:()=> 'alice::played',
    clientHeaders:h=>h, t:k=>k, setAppMessage:()=>errors++,renderCurrentRatingButton(){},
    fetch:(_url,options)=>{payload=JSON.parse(options.body);calls++; return new Promise(r=>{resolve=r;});}};
  vm.createContext(context);
  if(file.endsWith('app.js'))vm.runInContext(source.slice(source.indexOf('async function fetchHostApi('),source.indexOf('async function apiPost(')),context);
  vm.runInContext(source.slice(source.indexOf('function ratingSubmissionUserId('),source.indexOf('function ratingSubmissionKey(')),context);
  vm.runInContext(source.slice(source.indexOf('function serverRatingStatus('),source.indexOf('function normalizeRatingPromptItem(')),context);
  vm.runInContext(fn,context);
  const tick = () => new Promise(r=>setImmediate(r));
  const item = {id:'played',bvid:'BV1z84y1p7oS'};
  for(const response of [
    {ok:false,json:async()=>({ok:false,error:'offline'})},
    {ok:true,json:async()=>({ok:true,data:{success:false}})},
    {ok:true,json:async()=>{throw Error('bad JSON');}},
    {ok:true,json:async()=>({})},
    {ok:true,json:async()=>({ok:true,data:{}})}
  ]) {
    assert.equal(context.submitSongRating(item,4,button),true);
    assert.equal(button.disabled,true); assert.equal(button.attrs['aria-busy'],'true');
    assert.equal(state.ratingSubmittedKeys.size,0, 'pending is not confirmed');
    const before = calls;
    assert.equal(context.submitSongRating(item,4,button),false); assert.equal(calls,before);
    resolve(response); await tick();
    assert.equal(state.ratingSubmittedKeys.size,0);
    assert.equal(button.disabled,false); assert.equal(button.attrs['aria-busy'],undefined);
  }
  assert.equal(errors,5);
  context.submitSongRating(item,3,button);
  resolve({ok:true,json:async()=>({ok:true,data:{success:true,queued:true}})});await tick();
  assert.equal(state.ratingSubmittedKeys.size,0,'Deferred confirmation is not a submitted rating');
  assert.equal(state.ratingQueuedKeys.size,1);
  {
    assert.equal(context.savedSongRatingScore(item),3);
    assert.equal(context.submitSongRating(item,2,button),true,'Waiting score can be replaced');
    assert.equal(context.submitSongRating(item,1,button),false,'Replacement still guards in-flight requests');
    resolve({ok:true,json:async()=>({ok:true,data:{success:true,queued:true}})});await tick();
    assert.equal(context.savedSongRatingScore(item),2);
    state.data.song_ratings=[{play_id:'played',session_user_name:'Alice',status:'sending',score:2}];
    assert.equal(context.submitSongRating(item,5,button),false,'Sending score cannot be replaced');
  }
  state.data.song_ratings=[{play_id:'played',session_user_name:'Alice',status:'failed'}];
  assert.equal(context.serverRatingStatus(item),'failed');
  assert.equal(state.ratingQueuedKeys.size,0,'Server failure releases deferred dedup for explicit retry');
  state.pendingAutoRatings.set('played',{item});
  state.autoRatingFlushQueue.push({playId:'played',item});
  context.submitSongRating(item,4,button);
  if(file.endsWith('remote.js')) {
    assert.equal(state.pendingAutoRatings.size,0);
    assert.equal(state.autoRatingFlushQueue.length,0);
  }
  resolve({ok:true,json:async()=>({ok:true,data:{success:true}})}); await tick();
  assert.equal(state.ratingSubmittedKeys.size,1);
  assert.equal(context.submitSongRating(item,5,button),false);
  assert.equal(button.disabled,false);
  if(file.endsWith('remote.js')) {
    vm.runInContext(source.slice(source.indexOf('function flushPendingAutoRating('),source.indexOf('function flushAllPendingAutoRatings(')), context);
    const before=calls;
    context.flushPendingAutoRating('played',{item});assert.equal(calls,before);
    state.ratingSubmittedKeys.clear();context.window={BilikaraRemoteTransport:{mode:'lan'}};
    context.flushPendingAutoRating('played',{item});assert.equal(calls,before+1);assert.equal(payload.score,5);
    assert.equal(payload.automatic,true,'The Host counts one of these per performance');
    resolve({ok:true,json:async()=>({ok:true,data:{success:true,duplicate:true}})});await tick();
    assert.equal(state.ratingSubmittedKeys.size,0,'Nobody rated this song by hand');
    context.flushPendingAutoRating('played');assert.equal(calls,before+1,'Sent once by each phone');
  }
  if(file.endsWith('app.js')) {
    state.ratingSubmittedKeys.clear();state.ratingQueuedKeys.clear();
    state.data.song_ratings=[
      {play_id:'played',session_user_name:'Alice',status:'waiting',score:2},
      {play_id:'played',session_user_name:'Bob',status:'waiting',score:1}
    ];
    let requester='Alice';
    context.ratingSubmissionUserName=()=>requester;
    context.ratingSubmissionKey=()=>requester.toLowerCase()+'::played';
    assert.equal(context.submitSongRating(item,5,button),true);
    requester='Bob';
    resolve({ok:true,json:async()=>({ok:true,data:{success:true,queued:true}})});await tick();
    assert.equal(state.data.song_ratings[1].score,1,'Late completion cannot overwrite a different user’s rating projection');
    assert.equal(state.data.song_ratings[0].score,5,'Completion updates the original user’s saved projection');
    assert.equal(state.ratingSavedScores.get('alice::played'),5);
  }
  state.ratingSubmittedKeys.clear();state.ratingQueuedKeys.clear();state.ratingSavedScores.clear();
  state.data.song_ratings=[];
  assert.equal(context.submitSongRating(item,5,button),true);
  resolve({ok:true,json:async()=>({ok:true,data:{success:true,duplicate:true}})});await tick();
  assert.equal(state.ratingSavedScores.size,0,'A refused second rating is not remembered as saved');
  // An unsaved score belongs to the singer who chose it.
  const part = name => {const start=source.indexOf('function '+name+'(');return source.slice(start,source.indexOf('\n}',start)+2);};
  let singer='Alice';
  const current={id:'played',bvid:'BV1z84y1p7oS'};
  const prompt={ratingPromptElement:{},ratingPromptItems:{current},ratingPromptActiveTab:'',ratingPromptItemId:'played',
    ratingSubmittedKeys:new Set(),ratingPendingKeys:new Set(),ratingQueuedKeys:new Set(),ratingSavedScores:new Map(),
    data:{current_item:current,session_generation:1}};
  const dialog=vm.createContext({state:prompt,selectedRequesterName:()=>singer,renderRatingPromptContent(){},syncRatingPromptControls(){}});
  vm.runInContext(['ratingSubmissionUserName','ratingSubmissionPlayId','ratingSubmissionUserId','ratingBelongsToUser','ratingSubmissionKey',
    'serverRatingStatus','hasSubmittedSongRating','savedSongRatingScore','normalizeRatingPromptItem','previousRatingPromptItem',
    'ratingPromptItemsForItem','isItemRateable','refreshOpenRatingPrompt','activeRatingPromptItem','setRatingPromptActiveTab'].map(part).join('\n'),dialog);
  dialog.setRatingPromptActiveTab('current');
  Object.assign(prompt,{ratingPromptScore:2,ratingPromptScoreDirty:true});
  dialog.refreshOpenRatingPrompt(current);
  assert.equal(prompt.ratingPromptScore,2,'Unrelated snapshots keep the unsaved score');
  // The previous attempt can still be on its way through polling or SSE
  // when the user has already seen the HTTP failure and picked another score.
  for (const status of ['sending','failed','sending','accepted']) {
    prompt.data.song_ratings=[{play_id:'played',session_user_name:'Alice',status,score:4}];
    dialog.refreshOpenRatingPrompt(current);
    assert.equal(prompt.ratingPromptScore,2,status+' keeps the new choice separate from the sent score');
    assert.equal(prompt.ratingPromptScoreDirty,true);
    assert.equal(dialog.isItemRateable(current),status==='failed');
  }
  singer='Bob';
  dialog.refreshOpenRatingPrompt(current);
  assert.equal(prompt.ratingPromptScore,5,'Another singer starts without the unsaved score');
  assert.equal(prompt.ratingPromptScoreDirty,false);
  console.log(file + ' rating retries and busy/dedup guards: PASS');
 }
})().catch(e=>{console.error(e);process.exitCode=1;});
