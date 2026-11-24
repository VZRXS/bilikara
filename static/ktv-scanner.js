/* Shared client scanner. Decoding stays local; only the decoded text can enter
   the separately authorized assistance protocol. No network or storage here.
   The same file runs as the photo-decoding worker (see the worker block). */
(() => {
  "use strict";
  const global=typeof window!=="undefined"?window:self;
  const failure=code=>Object.assign(new Error(code),{code});
  // Imports: a 50 MP / 25 MB capture is decoded to a 1600px working frame; the
  // whole ladder has one wall-clock budget, enforced again by terminating the
  // worker. Larger inputs get an explicit "too large" error instead of risking
  // a WebView out-of-memory.
  const MAX_IMAGE_BYTES=25*1024*1024,MAX_IMAGE_PIXELS=50000000,WORK_EDGE=1600;
  const BUDGET_MS=4000,LOAD_MS=10000,DETECT_MS=1500;
  function decodedText(result){
    if(typeof result.data==="string"&&result.data&&!result.data.includes("�"))return result.data;
    const bytes=Uint8Array.from(result.binaryData||[]);
    if(!bytes.length)throw failure("qr_encoding");
    for(const encoding of ["utf-8","gbk"])try{
      const text=new TextDecoder(encoding,{fatal:true}).decode(bytes);
      if(text&&!text.includes("�"))return text;
    }catch{/* Some older embedded engines lack TextDecoder or its GBK table. */}
    // Preserve ASCII/UTF-8 scans without TextDecoder. Never invent a lossy GBK
    // credential: that environment must update its WebView or paste the URL.
    try{return decodeURIComponent(Array.from(bytes,byte=>`%${byte.toString(16).padStart(2,"0")}`).join(""));}
    catch{throw failure("qr_encoding");}
  }
  // Pixel views carry their mapping to the painted frame: frame = offset + view/scale.
  const view=(image,scale=1,x=0,y=0)=>({width:image.width,height:image.height,data:image.data,scale,x,y});
  // Area-average resampling: photographs of screens carry moiré and sensor
  // noise that nearest/bilinear decimation aliases into false module edges.
  function resample(source,region,max){
    const scale=Math.min(1,max/Math.max(region.width,region.height));
    if(scale===1&&!region.x&&!region.y&&region.width===source.width&&region.height===source.height)return source;
    const width=Math.max(1,Math.round(region.width*scale)),height=Math.max(1,Math.round(region.height*scale));
    const sums=new Float32Array(width*height*3),counts=new Uint32Array(width*height),data=new Uint8ClampedArray(width*height*4);
    for(let sy=region.y;sy<region.y+region.height;sy++){
      const ty=Math.min(height-1,Math.floor((sy-region.y)*height/region.height));
      for(let sx=region.x;sx<region.x+region.width;sx++){
        const tx=Math.min(width-1,Math.floor((sx-region.x)*width/region.width)),t=ty*width+tx,p=(sy*source.width+sx)*4;
        sums[t*3]+=source.data[p];sums[t*3+1]+=source.data[p+1];sums[t*3+2]+=source.data[p+2];counts[t]++;
      }
    }
    for(let t=0;t<counts.length;t++){const n=counts[t]||1;data[t*4]=sums[t*3]/n;data[t*4+1]=sums[t*3+1]/n;data[t*4+2]=sums[t*3+2]/n;data[t*4+3]=255;}
    return view({width,height,data},source.scale*width/region.width,source.x+region.x/source.scale,source.y+region.y/source.scale);
  }
  // 3x3 box smoothing suppresses screen-grid moiré finer than one module.
  function smooth(source){
    const {width,height}=source,data=new Uint8ClampedArray(source.data.length);
    for(let y=0;y<height;y++)for(let x=0;x<width;x++)for(let c=0;c<3;c++){
      let sum=0,count=0;
      for(let dy=-1;dy<=1;dy++)for(let dx=-1;dx<=1;dx++){const yy=y+dy,xx=x+dx;if(yy>=0&&xx>=0&&yy<height&&xx<width){sum+=source.data[(yy*width+xx)*4+c];count++;}}
      data[(y*width+x)*4+c]=sum/count;
    }
    for(let i=3;i<data.length;i+=4)data[i]=255;
    return view({width,height,data},source.scale,source.x,source.y);
  }
  // Adaptive crop: the densest block of strong luminance edges is the code.
  function focusRegion(source){
    const grid=24,cellW=source.width/grid,cellH=source.height/grid,density=new Float64Array(grid*grid);
    const step=Math.max(1,Math.floor(Math.min(source.width,source.height)/400));
    const luma=(x,y)=>{const p=(y*source.width+x)*4;return source.data[p]*0.299+source.data[p+1]*0.587+source.data[p+2]*0.114;};
    for(let y=0;y+step<source.height;y+=step)for(let x=0;x+step<source.width;x+=step){
      const here=luma(x,y);
      if(Math.abs(here-luma(x+step,y))+Math.abs(here-luma(x,y+step))>48)density[Math.min(grid-1,Math.floor(y/cellH))*grid+Math.min(grid-1,Math.floor(x/cellW))]++;
    }
    let best=0;for(let i=1;i<density.length;i++)if(density[i]>density[best])best=i;
    if(!density[best])return null;
    const keep=density[best]*0.3,seen=new Uint8Array(grid*grid),stack=[best];seen[best]=1;
    let left=grid,top=grid,right=0,bottom=0;
    while(stack.length){
      const cell=stack.pop(),cx=cell%grid,cy=Math.floor(cell/grid);
      left=Math.min(left,cx);right=Math.max(right,cx);top=Math.min(top,cy);bottom=Math.max(bottom,cy);
      for(const [dx,dy] of [[1,0],[-1,0],[0,1],[0,-1]]){const nx=cx+dx,ny=cy+dy,next=ny*grid+nx;if(nx>=0&&ny>=0&&nx<grid&&ny<grid&&!seen[next]&&density[next]>=keep){seen[next]=1;stack.push(next);}}
    }
    // One cell of margin keeps the quiet zone; never return the whole frame.
    const x=Math.max(0,Math.floor((left-1)*cellW)),y=Math.max(0,Math.floor((top-1)*cellH));
    const width=Math.min(source.width,Math.ceil((right+2)*cellW))-x,height=Math.min(source.height,Math.ceil((bottom+2)*cellH))-y;
    return width*height<source.width*source.height*0.8?{x,y,width,height}:null;
  }
  function centerRegion(source,fraction){
    const width=Math.round(source.width*fraction),height=Math.round(source.height*fraction);
    return {x:Math.floor((source.width-width)/2),y:Math.floor((source.height-height)/2),width,height};
  }
  const wholeOf=frame=>({x:0,y:0,width:frame.width,height:frame.height});
  // Cheap first, then the progressively more expensive recoveries; the
  // camera loop keeps only the first attempt to preserve its frame cadence.
  function* attempts(frame,thorough){
    const primary=resample(frame,wholeOf(frame),1024);
    yield {image:primary,inversion:"attemptBoth"};
    if(!thorough)return;
    const focus=focusRegion(primary);
    const toFrame=region=>region&&({x:Math.floor(region.x/primary.scale),y:Math.floor(region.y/primary.scale),
      width:Math.min(frame.width-Math.floor(region.x/primary.scale),Math.ceil(region.width/primary.scale)),
      height:Math.min(frame.height-Math.floor(region.y/primary.scale),Math.ceil(region.height/primary.scale))});
    const focused=toFrame(focus);
    // Ordered by measured recovery rate per cost on synthetic screen photos.
    yield {image:smooth(primary)};
    if(focused){yield {image:resample(frame,focused,1400)};yield {image:resample(frame,focused,720)};yield {image:smooth(resample(frame,focused,1024))};}
    yield {image:resample(frame,centerRegion(frame,0.6),1400)};
    yield {image:resample(frame,wholeOf(frame),768)};
    yield {image:resample(frame,wholeOf(frame),512)};
    if(Math.max(frame.width,frame.height)>1024)yield {image:frame};
  }
  // Frame-coordinate box of a decoded code, padded past its finder edges.
  function boxOf(result,image){
    const points=Object.values(result.location);
    const xs=points.map(p=>image.x+p.x/image.scale),ys=points.map(p=>image.y+p.y/image.scale);
    const pad=Math.max(2,(Math.max(...xs)-Math.min(...xs))*0.04);
    return {left:Math.min(...xs)-pad,top:Math.min(...ys)-pad,right:Math.max(...xs)+pad,bottom:Math.max(...ys)+pad};
  }
  function masked(image,boxes){
    if(!boxes.length)return image.data;
    const data=new Uint8ClampedArray(image.data);
    for(const box of boxes){
      const left=Math.max(0,Math.floor((box.left-image.x)*image.scale)),right=Math.min(image.width,Math.ceil((box.right-image.x)*image.scale));
      const top=Math.max(0,Math.floor((box.top-image.y)*image.scale)),bottom=Math.min(image.height,Math.ceil((box.bottom-image.y)*image.scale));
      if(right>left)for(let y=top;y<bottom;y++)data.fill(255,(y*image.width+left)*4,(y*image.width+right)*4);
    }
    return data;
  }
  // Reads every code visible in one view: each found code is masked before the
  // next pass. Copies of one payload are one code; a different one is ambiguous.
  function scanView(image,found,inversion="attemptBoth",limit=4){
    for(let pass=0;pass<limit;pass++){
      const result=global.jsQR(masked(image,found.map(code=>code.box)),image.width,image.height,{inversionAttempts:inversion});
      if(!result)return;
      const text=decodedText(result);
      if(found.some(code=>code.text!==text))throw failure("qr_multiple");
      found.push({text,box:boxOf(result,image)});
    }
  }
  // One macrotask yield; the handle is released once it fires.
  const tick=()=>new Promise(resolve=>{const id=setTimeout(()=>{clearTimeout(id);resolve();},0);});
  const clock=()=>global.performance?.now?.()??Date.now();
  // Shared by the worker and the main-thread fallback. Imports stop the ladder
  // at 60% of the budget so the full-frame ambiguity check still has time.
  async function search(frame,{thorough=false,known=[],budgetMs=BUDGET_MS,now=clock,pause=tick,alive=()=>true}={}){
    // A view is verified only if it was scanned with every code found so far
    // masked: several unmasked codes can stop jsQR reading any of them.
    const start=now(),found=known.map(code=>({...code})),scanned=new Map();
    const due=share=>{if(thorough&&now()-start>budgetMs*share)throw failure("qr_timeout");};
    let primary=null;
    if(!found.length){
      for(const attempt of attempts(frame,thorough)){
        if(!alive())return null;
        primary??=attempt.image;due(0.6);
        scanView(attempt.image,found,attempt.inversion||"dontInvert");scanned.set(attempt.image,found.length);
        if(found.length)break;
        if(thorough)await pause();
      }
      if(!found.length)return null;
    }
    primary??=resample(frame,wholeOf(frame),1024);
    // Verify uniqueness cheapest first: the primary view, its overlapping
    // quadrants (several codes in one view can hide each other), then for
    // imports the full working frame, where a small code may only resolve.
    function* checks(){
      yield primary;
      for(const [fx,fy] of [[0,0],[0.4,0],[0,0.4],[0.4,0.4]])
        yield resample(primary,{x:Math.floor(primary.width*fx),y:Math.floor(primary.height*fy),width:Math.round(primary.width*0.6),height:Math.round(primary.height*0.6)},Infinity);
      if(thorough)yield frame;
    }
    for(const image of checks()){
      if(scanned.get(image)===found.length)continue;
      if(!alive())return null;
      if(thorough){due(1);await pause();}
      scanView(image,found,"dontInvert");scanned.set(image,found.length);
    }
    return found[0].text;
  }
  // Worker mode: decode one imported frame off the main thread. The page
  // terminates this worker on timeout or when the scanner closes.
  if(typeof document==="undefined"&&typeof importScripts==="function"){
    importScripts("qr-decoder.js");
    self.onmessage=async({data})=>{
      try{
        const frame=view({width:data.width,height:data.height,data:new Uint8ClampedArray(data.buffer)});
        self.postMessage({text:await search(frame,{thorough:true,known:data.known||[],budgetMs:data.budgetMs,pause:async()=>{}})});
      }catch(error){self.postMessage({code:error.code||"qr_read"});}
    };
    return;
  }
  const workerUrl=global.document?.currentScript?.src||"";
  const nativeBox=value=>{const b=value.boundingBox;return b?{left:b.x-4,top:b.y-4,right:b.x+b.width+4,bottom:b.y+b.height+4}:{left:0,top:0,right:0,bottom:0};};
  async function detectNative(detector,source){
    if(!detector)return [];
    try{
      const values=await Promise.race([detector.detect(source),new Promise(resolve=>setTimeout(()=>resolve(null),DETECT_MS))]);
      return Array.isArray(values)?values.filter(value=>typeof value.rawValue==="string"&&value.rawValue&&!value.rawValue.includes("�")):[];
    }catch{return [];/* native API may be incomplete; use the bundled decoder */}
  }
  // A native single result is still verified by the bundled decoder, which
  // masks it and looks for a different code.
  async function nativeKnown(detector,source){
    const values=await detectNative(detector,source);
    if(new Set(values.map(value=>value.rawValue)).size>1)throw failure("qr_multiple");
    return values.length?[{text:values[0].rawValue,box:nativeBox(values[0])}]:[];
  }
  async function decode(canvas,detector=null,options={}){
    const known=await nativeKnown(detector,canvas);
    const context=canvas.getContext("2d",{willReadFrequently:true});
    return search(view(context.getImageData(0,0,canvas.width,canvas.height)),{...options,known});
  }
  function coverRegion(width, height, targetWidth, targetHeight) {
    if (![width,height,targetWidth,targetHeight].every(value => Number.isFinite(value) && value > 0)) throw failure("qr_read");
    const scale = Math.max(targetWidth/width, targetHeight/height);
    const visibleWidth = targetWidth/scale, visibleHeight = targetHeight/scale;
    return {x:(width-visibleWidth)/2, y:(height-visibleHeight)/2, width:visibleWidth, height:visibleHeight};
  }
  function create({video,onDecode,onError}){
    let generation=0,stream=null,frame=null,reader=null,objectUrl=null,lastFrame=0,cancelRead=null,cancelCamera=null,cancelWork=null;
    const canvas=document.createElement("canvas");
    let detector=null,detectorRead=false;
    function nativeDetector(){
      if(detectorRead)return detector;detectorRead=true;
      const data=document.documentElement?.dataset;
      const userAgent=String(navigator.userAgent||"");
      const embeddedAndroid=(data?.nativeHost==="true"&&data?.hostPlatform==="android")
        || (/Android/i.test(userAgent)&&/\bwv\b/i.test(userAgent));
      // Some Android WebViews expose BarcodeDetector but its JNI provider
      // crashes the process when the embedding app has no GMS metadata. A JS
      // catch cannot recover that failure. Use the existing local pixel decoder
      // there, and never bind any native detector during page initialization.
      if(!embeddedAndroid)try{if(window.BarcodeDetector)detector=new BarcodeDetector({formats:["qr_code"]});}catch{/* bundled fallback */}
      return detector;
    }
    const current=ticket=>ticket===generation;
    const waitingForAndroidPermission=()=>document.documentElement?.dataset?.nativeHost==="true"
      &&document.documentElement.dataset.hostPlatform==="android"&&cancelCamera!==null&&stream===null;
    function stop(){
      generation++;if(frame!==null)cancelAnimationFrame(frame);frame=null;
      const canceled=Object.assign(new Error("Scanner closed"),{name:"AbortError"});
      cancelRead?.(canceled);cancelRead=null;cancelCamera?.(canceled);cancelCamera=null;cancelWork?.();cancelWork=null;
      stream?.getTracks().forEach(track=>track.stop());stream=null;video.pause();video.srcObject=null;video.hidden=true;
      if(reader){reader.onload=null;reader.onerror=null;reader.src="";reader=null;}
      if(objectUrl)URL.revokeObjectURL(objectUrl);objectUrl=null;
    }
    function paint(source,width,height,region={x:0,y:0,width,height},max=1024){
      if(!width||!height)throw failure("qr_read");
      const scale=Math.min(1,max/Math.max(region.width,region.height));canvas.width=Math.max(1,Math.round(region.width*scale));canvas.height=Math.max(1,Math.round(region.height*scale));
      const context=canvas.getContext("2d",{willReadFrequently:true});context.imageSmoothingEnabled=true;context.imageSmoothingQuality="high";context.fillStyle="#fff";context.fillRect(0,0,canvas.width,canvas.height);context.drawImage(source,region.x,region.y,region.width,region.height,0,0,canvas.width,canvas.height);
    }
    async function deliver(ticket){
      const raw=await decode(canvas,nativeDetector(),{alive:()=>current(ticket)});
      if(!current(ticket)||!raw)return false;
      if(raw.length>12000)throw failure("qr_read");
      stop();await onDecode(raw);return true;
    }
    async function camera(){
      stop();const ticket=generation;
      if(!window.isSecureContext||!navigator.mediaDevices?.getUserMedia)throw failure("camera_secure");
      let timer;
      const pending=navigator.mediaDevices.getUserMedia({audio:false,video:{facingMode:{ideal:"environment"}}});
      pending.then(value=>{if(!current(ticket))value.getTracks().forEach(t=>t.stop());},()=>{});
      try{
        const value=await Promise.race([pending,new Promise((_,reject)=>{cancelCamera=reject;timer=setTimeout(()=>reject(failure("camera_permission")),30000);})]);
        if(!current(ticket)){value.getTracks().forEach(t=>t.stop());return;}
        // A permission Activity may hide Android's WebView. Preserve its pending
        // result, but never attach or retain a camera after a real background exit.
        if(document.hidden){value.getTracks().forEach(t=>t.stop());stop();return;}
        stream=value;video.srcObject=value;video.hidden=false;await video.play();
        if(!current(ticket))return;
        async function scan(time){
          frame=null;if(!current(ticket))return;
          try{if(time-lastFrame>=400&&video.readyState>=2){lastFrame=time;paint(video,video.videoWidth,video.videoHeight,coverRegion(video.videoWidth,video.videoHeight,video.clientWidth||video.videoWidth,video.clientHeight||video.videoHeight));if(await deliver(ticket))return;}}
          catch(error){if(current(ticket)){stop();onError(error);}return;}
          if(current(ticket))frame=requestAnimationFrame(scan);
        }
        frame=requestAnimationFrame(scan);
      }catch(error){if(current(ticket)){stop();throw failure(error.code||"camera_permission");}}
      finally{clearTimeout(timer);if(current(ticket))cancelCamera=null;}
    }
    // Decode at the working size where supported so a large capture is not
    // expanded at full resolution a second time for the canvas.
    async function paintImport(file,image,width,height){
      const scale=Math.min(1,WORK_EDGE/Math.max(width,height)),w=Math.max(1,Math.round(width*scale)),h=Math.max(1,Math.round(height*scale));
      let bitmap=null;
      if(typeof global.createImageBitmap==="function")try{bitmap=await global.createImageBitmap(file,{resizeWidth:w,resizeHeight:h,resizeQuality:"high"});}catch{bitmap=null;}
      try{if(bitmap)paint(bitmap,w,h,undefined,WORK_EDGE);else paint(image,width,height,undefined,WORK_EDGE);}finally{bitmap?.close?.();}
    }
    // Resolves to the text, null when nothing was found, or undefined when no
    // worker could start (the caller then decodes on the main thread).
    function inWorker(image,known){
      if(!workerUrl||typeof global.Worker!=="function")return Promise.resolve(undefined);
      let instance;try{instance=new global.Worker(workerUrl);}catch{return Promise.resolve(undefined);}
      return new Promise((resolve,reject)=>{
        let timer=null;
        const finish=(settle,value)=>{clearTimeout(timer);instance.terminate();cancelWork=null;settle(value);};
        cancelWork=()=>finish(resolve,null);
        timer=setTimeout(()=>finish(reject,failure("qr_timeout")),BUDGET_MS+1000);
        instance.onmessage=({data})=>data.code?finish(reject,failure(data.code)):finish(resolve,data.text??null);
        instance.onerror=event=>{event.preventDefault?.();finish(resolve,undefined);};
        instance.postMessage({width:image.width,height:image.height,buffer:image.data.buffer,known,budgetMs:BUDGET_MS},[image.data.buffer]);
      });
    }
    async function decodeImport(ticket){
      const known=await nativeKnown(nativeDetector(),canvas);
      if(!current(ticket))return null;
      const read=()=>canvas.getContext("2d",{willReadFrequently:true}).getImageData(0,0,canvas.width,canvas.height);
      const result=await inWorker(read(),known);
      if(result!==undefined)return result;
      return search(view(read()),{thorough:true,known,alive:()=>current(ticket)});
    }
    async function file(file){
      stop();const ticket=generation;
      if(!file||(file.type&&!file.type.startsWith("image/")))throw failure("qr_read");
      if(file.size>MAX_IMAGE_BYTES)throw failure("qr_too_large");
      const image=new Image();reader=image;objectUrl=URL.createObjectURL(file);
      try{
        await new Promise((resolve,reject)=>{
          const timer=setTimeout(()=>{cancelRead=null;reject(failure("qr_read"));},LOAD_MS);
          cancelRead=error=>{clearTimeout(timer);reject(error);};
          image.onload=()=>{clearTimeout(timer);cancelRead=null;resolve();};
          image.onerror=()=>{clearTimeout(timer);cancelRead=null;reject(failure("qr_read"));};
          image.src=objectUrl;
        });
        if(!current(ticket))return;
        const width=image.naturalWidth,height=image.naturalHeight;
        if(!width||!height)throw failure("qr_read");
        if(width*height>MAX_IMAGE_PIXELS)throw failure("qr_too_large");
        await paintImport(file,image,width,height);
        if(!current(ticket))return;
        const raw=await decodeImport(ticket);
        if(!current(ticket))return;
        if(!raw)throw failure("qr_not_found");
        if(raw.length>12000)throw failure("qr_read");
        stop();await onDecode(raw);
      }finally{if(current(ticket))stop();}
    }
    return Object.freeze({camera,file,stop,waitingForAndroidPermission});
  }
  // The same acquisition surface is mounted by mobile Host and Remote.
  // A live camera is optional; HTTP uses the system picture/capture picker.
  function surface({root,prefix,translate,onDecode,onError,onCamera,onFile}){
    root.classList.add("ktv-scan-view");
    root.innerHTML=`<video id="${prefix}-camera-preview" playsinline muted hidden></video>
      <button type="button" id="${prefix}-capture" class="ktv-scan-capture" data-i18n-aria-label="ktv.camera"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M8 4H4v4m12-4h4v4M4 16v4h4m12-4v4h-4M8 8h3v3H8zm5 0h3v3h-3zm-5 5h3v3H8zm5 0h3v3h-3z"/></svg></button>
      <button type="button" id="${prefix}-import" class="ktv-scan-gallery" data-i18n-aria-label="purek.import"><svg viewBox="0 0 24 24" aria-hidden="true"><rect x="3" y="3" width="18" height="18" rx="3"/><circle cx="8" cy="8" r="1.5"/><path d="m4 17 5-5 4 4 3-3 5 5"/></svg></button>
      <input id="${prefix}-image-input" type="file" accept="image/*" hidden>
      <input id="${prefix}-capture-input" type="file" accept="image/*" capture="environment" hidden>`;
    const video=root.querySelector("video"),gallery=root.querySelector(".ktv-scan-gallery"),capture=root.querySelector(".ktv-scan-capture");
    const imageInput=root.querySelector(`#${prefix}-image-input`),captureInput=root.querySelector(`#${prefix}-capture-input`);
    const scanner=create({video,onDecode,onError});
    const live=()=>window.isSecureContext&&typeof navigator.mediaDevices?.getUserMedia==="function";
    const localize=()=>{gallery.setAttribute("aria-label",translate("purek.import"));capture.setAttribute("aria-label",translate("ktv.camera"));};
    localize();document.addEventListener("bilikara:i18n",localize);
    gallery.addEventListener("click",()=>{imageInput.value="";imageInput.click();});
    capture.addEventListener("click",onCamera);
    for(const input of[imageInput,captureInput])input.addEventListener("change",()=>{const file=input.files?.[0];if(file)onFile(file,input);});
    return Object.freeze({...scanner,gallery,video,imageInput,captureInput,
      setDisabled(value){gallery.disabled=value;capture.disabled=value;},
      stop(){scanner.stop();imageInput.value="";captureInput.value="";},
      open(){if(live())return scanner.camera();captureInput.value="";captureInput.click();return Promise.resolve();}
    });
  }
  function validOfficial(raw){try{const u=new URL(raw);return ["http:","https:"].includes(u.protocol)
    &&(u.hostname==="wx.chunk.cn"&&u.pathname.replace(/\/$/,"")==="/projection/login"||u.hostname==="conn.dolphinstar.cn"&&u.pathname==="/Remote")
    &&!u.username&&!u.password&&!u.port&&!u.hash;}catch{return false;}}
  function classify(raw) {
    if (typeof raw !== 'string' || !raw.trim() || raw.length > 12000) return {kind:'invalid'};
    const trimmed = raw.trim();
    const value = trimmed.startsWith('conn.dolphinstar.cn/Remote?') ? 'https://' + trimmed : trimmed;
    const scheme = /^([a-z][a-z0-9+.-]*):/i.exec(value)?.[1]?.toLowerCase();
    if (!scheme) return {kind:'text', value};
    if (!['http', 'https'].includes(scheme)) {
      return ['javascript', 'data', 'file', 'content', 'intent', 'blob'].includes(scheme)
        ? {kind:'invalid'} : {kind:'unsupported', value};
    }
    const unsafe = /[\u0000-\u0020\u007f\\<>"`]/;
    if (value.length > 4096 || !/^https?:\/\/[^/?#]/i.test(value) || unsafe.test(value)) return {kind:'invalid'};
    let url;
    try {
      url = new URL(value);
    } catch { return {kind:'invalid'}; }
    if (!url.hostname || url.port === '0' || url.username || url.password || /^https?:\/\/[^/?#]*@/i.test(value)) return {kind:'invalid'};
    const host = url.hostname.replace(/\.+$/, '');
    if (host === 'wx.chunk.cn' || host === 'conn.dolphinstar.cn') return {kind:'purek', value};
    try {
      if (/[\u0000-\u001f\u007f\\]/.test(decodeURIComponent(url.pathname + url.search + url.hash))) return {kind:'invalid'};
    } catch { return {kind:'invalid'}; }
    return {kind:'web', value:url.href, preview:url.origin};
  }
  function vendorHint(code) {
    return ['purek_qr_lebo','purek_qr_youzi','purek_qr_dangbei'].includes(code) ? 'purek.error.'+code.slice(6) : '';
  }
  window.BilikaraKtvScanner=Object.freeze({create,surface,decode,search,limits:Object.freeze({MAX_IMAGE_BYTES,MAX_IMAGE_PIXELS,WORK_EDGE,BUDGET_MS}),validOfficial,coverRegion,classify,vendorHint});
})();
