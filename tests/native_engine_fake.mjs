// Deterministic in-page media engine for Host browser tests. It follows the
// bridge protocol of static/native-playback.js and src-tauri/src/native_media.rs
// (Android: the BilikaraAndroidLocal port; desktop/iOS: the Tauri test bridge).
// Passed to context.addInitScript, so it must stay self-contained.
export function installFakeEngine(engine = "gstreamer") {
  const fields=['playback_generation','item_id','item_incarnation_id','selected_audio_variant_id','artifact_set_id'];
  const same=(a,b)=>Boolean(a&&b&&fields.every(k=>a[k]===b[k]));
  const listeners=new Set(),log=[];let seq=0,seekId=0,current=null,preference=engine==='android'?'legacy':engine,failLoad=false;
  // Both shells report whether a replaced document's execution still owns a sink.
  const status=()=>engine==='ios'?{platform:'ios',preference,configured:preference,
    ios:{available:true},retirement_pending:false,active_execution:current?.execution??null}
    : engine==='android'?{platform:'android',configured:preference,android:{available:true},
    retirement_pending:false,active_execution:current?.execution??null}:({platform:'linux',preference,default_engine:'gstreamer',configured:preference,
    gstreamer:{available:true,qualification:'browser-test',reason:null,version:'test',missing:[]},retirement_pending:false});
  const emit=(program,type,extra={})=>{
    const observation={seq:++seq,program,type,position:current?.position??0,duration:current?.duration??null,
      intent_playing:Boolean(current?.intent),at_ms:Date.now(),execution_id:current?.execution,...extra};
    log.push({observation:{type,generation:program.playback_generation,seq:observation.seq,position:observation.position}});
    for(const handler of [...listeners])handler({payload:observation});
    return observation;
  };
  setInterval(()=>{
    if(!current?.playing)return;
    current.position=Math.min(current.duration,current.position+.1);
    if(current.position>=current.duration){current.playing=false;current.intent=false;emit(current.program,'eos',{drained:true,watchdog:false});}
    else emit(current.program,'position');
  },100);
  function command(c){
    log.push({command:c.op,generation:c.program?.playback_generation??null,seconds:c.seconds??c.start_seconds??null,play:c.play??null,delay:c.av_delay_ms??null});
    if(c.op==='settings')return{accepted:true,seek_id:null};
    if(c.op==='load'){
      if(failLoad)return{accepted:false,code:'test-load-failure'};
      if(current&&current.program.playback_generation>c.program.playback_generation)return{accepted:false,code:'stale-program'};
      current={program:c.program,execution:c.execution_id,position:c.start_seconds||0,duration:Number(window.__fakeEngineDuration||60),intent:Boolean(c.play),playing:false};
      const loaded=current;
      setTimeout(()=>{if(current!==loaded)return;emit(loaded.program,'loading');emit(loaded.program,'ready');
        if(loaded.intent){loaded.playing=true;emit(loaded.program,'playing');}else emit(loaded.program,'paused');},40);
      return{accepted:true,seek_id:null};
    }
    if(c.op==='stop'&&!current)return{accepted:true,seek_id:null};
    if(!current||!same(c.program,current.program))return{accepted:false,code:'stale-program'};
    const active=current;
    switch(c.op){
      case'play':if(active.position>=active.duration)return{accepted:false,code:'program-ended'};
        active.intent=true;active.playing=true;setTimeout(()=>emit(active.program,'playing'),10);return{accepted:true,seek_id:null};
      case'pause':active.intent=false;active.playing=false;setTimeout(()=>emit(active.program,'paused'),10);return{accepted:true,seek_id:null};
      case'seek':{const id=++seekId;if(typeof c.play==='boolean')active.intent=c.play;active.playing=false;
        active.position=Math.min(active.duration,c.seconds);
        setTimeout(()=>{if(current!==active)return;emit(active.program,'seek-settled',{seek_id:id});
          if(active.intent){active.playing=true;emit(active.program,'playing');}else emit(active.program,'paused');},30);
        return{accepted:true,seek_id:id};}
      case'stop':current=null;setTimeout(()=>emit(active.program,'stopped'),5);return{accepted:true,seek_id:null};
      default:return{accepted:false,code:'unsupported'};
    }
  }
  if(engine==='android'){
    listeners.add(({payload})=>port.onmessage?.({data:JSON.stringify({observation:payload})}));
    const port={postMessage(raw){
      const {id,method,body}=JSON.parse(raw);
      const reply=result=>port.onmessage?.({data:JSON.stringify({id,result})});
      if(method==='document')reply({accepted:true});
      if(method==='status')reply(status());
      if(method==='preference'){preference=body.engine;reply(status());}
      if(method==='surface'){log.push({surface:body.visible});reply({});}
      if(method==='command'){
        if(body.op==='stop'&&window.__holdNativeStop){
          window.__releaseNativeStop=()=>reply(command(body));
        } else reply(command(body));
      }
    }};
    window.BilikaraAndroidLocal=port;
    window.__fakeEngine={log,emit,current:()=>current};
    return;
  }
  window.__BILIKARA_MEDIA_ENGINE_TEST_BRIDGE__={
    async invoke(name,args){
      if(name==='get_media_engine_status')return status();
      if(name==='set_media_engine_preference'){preference=args.engine;return status();}
      if(name==='media_engine_command')return command(args.command);
      if(name==='set_media_engine_surface'){log.push({surface:args.surface.visible,rect:args.surface});return null;}
      if(name==='get_media_engine_snapshot')return{engine:current&&{program:current.program}};
      throw new Error('unsupported test command '+name);
    },
    async listen(event,handler){
      if(event!=='media-engine://observation')throw new Error('unexpected event '+event);
      listeners.add(handler);return()=>listeners.delete(handler);
    },
  };
  window.__fakeEngine={log,emit,current:()=>current,setFailLoad:v=>{failLoad=v;},same};
}
