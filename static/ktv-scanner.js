/* Shared client scanner. Decoding stays local; only the decoded text can enter
   the separately authorized assistance protocol. No network or storage here.
   The same file runs as the photo-decoding worker (see the worker block). */
(() => {
  "use strict";
  function classifyRemoteTarget(raw, localUrls = [], now = Date.now()) {
    if (typeof raw !== "string" || raw.length > 512 || /\s/.test(raw)) return {kind: "invalid"};
    const room = /^https:\/\/rtc\.kevinx96\.icu\/remote(?:\.html)?#room=[A-Za-z0-9_-]{27}&join=[A-Za-z0-9_-]{43}&expires=([1-9]\d{0,15})$/.exec(raw);
    if (room && Number.isSafeInteger(Number(room[1]))) {
      return Number(room[1]) > now ? {kind: "public", target: raw.replace("/remote.html#", "/remote#")} : {kind: "expired"};
    }
    const lan = /^http:\/\/(\d{1,3}(?:\.\d{1,3}){3}):([1-9]\d{0,4})\/remote(?:\/|\.html)?$/.exec(raw);
    if (!lan || Number(lan[2]) > 65535) return {kind: "invalid"};
    const parts = lan[1].split(".");
    if (parts.some(s => String(Number(s)) !== s || Number(s) > 255)) return {kind: "invalid"};
    const [a, b] = parts.map(Number);
    if (a === 127 || localUrls.some(value => {
      try { return new URL(value).hostname === lan[1]; } catch { return false; }
    })) return {kind: "self"};
    if (!(a === 10 || a === 172 && b >= 16 && b <= 31 || a === 192 && b === 168 ||
      a === 169 && b === 254 || a === 100 && b >= 64 && b <= 127)) return {kind: "invalid"};
    return {kind: "lan", target: `http://${lan[1]}:${lan[2]}/remote`};
  }
  if (typeof module === "object" && module.exports) { module.exports = {classifyRemoteTarget}; return; }
  const global=typeof window!=="undefined"?window:self;
  const failure=code=>Object.assign(new Error(code),{code});
  // Imports: at most 25 MB / 50 MP, decoded in a worker to a 1600px working
  // frame plus a finer view for small codes. Larger inputs get an explicit
  // "too large" error instead of risking a WebView out-of-memory.
  const MAX_IMAGE_BYTES=25*1024*1024,MAX_IMAGE_PIXELS=50000000,WORK_EDGE=1600;
  // One deadline covers the whole import (load, bitmap, detection, decoding);
  // decoding may use what remains of it, so slower devices still finish the
  // uniqueness checks; no result is accepted at or after it. BUDGET_MS bounds
  // other decodes (camera frames). The source is decoded once, to at most
  // FINE_EDGE (its native-scale tiles are the costliest checks on noisy
  // photos); without engine-side resizing only sources up to
  // FULL_DECODE_PIXELS are expanded at full size.
  const BUDGET_MS=4000,IMPORT_MS=8000,DETECT_MS=1500,FINE_EDGE=2048,FULL_DECODE_PIXELS=24000000;
  // A source larger than FINE_EDGE can hold a code too small for the fine view.
  // Small, isolated clusters of luma steps above the photo's own noise level
  // there are read again from the source at full resolution: at most
  // SPOT_LIMIT crops of SPOT_MIN..SPOT_MAX px, densest first. Further
  // candidates are not read (a documented limit).
  const SPOT_LIMIT=4,SPOT_MIN=256,SPOT_MAX=768,SPOT_PAD=32;
  // Synchronous decoder steps cannot be interrupted, so a serial step starts
  // only if a conservative estimate fits: at least STEP_FLOOR_MS; before any
  // step is measured, the worst case seen on noisy photos (about 1 s per
  // megapixel); afterwards STEP_SAFETY times the slowest measured rate for
  // the view's size and the longest step so far.
  const STEP_FLOOR_MS=250,STEP_MS_PER_MEGAPIXEL=1000,STEP_SAFETY=1.5;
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
    if(scale===1){
      const data=new Uint8ClampedArray(width*height*4);
      for(let y=0;y<height;y++){
        const offset=((region.y+y)*source.width+region.x)*4;
        data.set(source.data.subarray(offset,offset+width*4),y*width*4);
      }
      return view({width,height,data},source.scale,source.x+region.x/source.scale,source.y+region.y/source.scale);
    }
    const sums=new Float32Array(width*height*3),counts=new Uint32Array(width*height),data=new Uint8ClampedArray(width*height*4);
    // The same per-pixel mapping and accumulation order, with the column
    // mapping computed once per call instead of once per pixel.
    const pixels=source.data,columns=new Int32Array(region.width);
    for(let i=0;i<region.width;i++)columns[i]=Math.min(width-1,Math.floor(i*width/region.width));
    for(let sy=region.y;sy<region.y+region.height;sy++){
      const row=Math.min(height-1,Math.floor((sy-region.y)*height/region.height))*width;
      let p=(sy*source.width+region.x)*4;
      for(let i=0;i<region.width;i++,p+=4){
        const t=row+columns[i],s=t*3;
        sums[s]+=pixels[p];sums[s+1]+=pixels[p+1];sums[s+2]+=pixels[p+2];counts[t]++;
      }
    }
    for(let t=0;t<counts.length;t++){const n=counts[t]||1;data[t*4]=sums[t*3]/n;data[t*4+1]=sums[t*3+1]/n;data[t*4+2]=sums[t*3+2]/n;data[t*4+3]=255;}
    return view({width,height,data},source.scale*width/region.width,source.x+region.x/source.scale,source.y+region.y/source.scale);
  }
  // 3x3 box smoothing suppresses screen-grid moiré finer than one module.
  // Separable integer sums: the same window sums and counts (exact integers),
  // so the same rounded values as summing all nine neighbours per pixel.
  function smooth(source){
    const {width,height}=source,pixels=source.data,data=new Uint8ClampedArray(pixels.length);
    const rows=new Uint16Array(width*height*3),columns=new Uint8Array(width);
    for(let x=0;x<width;x++)columns[x]=(x>0)+1+(x+1<width);
    for(let y=0;y<height;y++)for(let x=0;x<width;x++){
      const p=(y*width+x)*4,t=(y*width+x)*3;
      for(let c=0;c<3;c++)rows[t+c]=pixels[p+c]+(x>0?pixels[p-4+c]:0)+(x+1<width?pixels[p+4+c]:0);
    }
    for(let y=0;y<height;y++){
      const vertical=(y>0)+1+(y+1<height);
      for(let x=0;x<width;x++){
        const t=(y*width+x)*3,p=(y*width+x)*4,count=vertical*columns[x];
        for(let c=0;c<3;c++)data[p+c]=(rows[t+c]+(y>0?rows[t-width*3+c]:0)+(y+1<height?rows[t+width*3+c]:0))/count;
        data[p+3]=255;
      }
    }
    return view({width,height,data},source.scale,source.x,source.y);
  }
  // Adaptive crop: the densest block of strong luminance edges is the code.
  function focusRegion(source){
    const grid=24,cellW=source.width/grid,cellH=source.height/grid,density=new Float64Array(grid*grid);
    const step=Math.max(1,Math.floor(Math.min(source.width,source.height)/400));
    // The same samples and luma formula, computed once into a flat array
    // (sample (i,j) is pixel (i*step,j*step)); cell columns once per call.
    const sourceWidth=source.width,sourceHeight=source.height,pixels=source.data;
    const columns=Math.ceil(sourceWidth/step),rows=Math.ceil(sourceHeight/step),luma=new Float64Array(columns*rows),cellOf=new Int32Array(columns);
    for(let j=0;j<rows;j++){const y=j*step;for(let i=0;i<columns;i++){const p=(y*sourceWidth+i*step)*4;luma[j*columns+i]=pixels[p]*0.299+pixels[p+1]*0.587+pixels[p+2]*0.114;}}
    for(let i=0;i<columns;i++)cellOf[i]=Math.min(grid-1,Math.floor(i*step/cellW));
    // Global lookups inside per-pixel loops are slow in some contexts.
    const abs=Math.abs;
    for(let j=0;(j+1)*step<sourceHeight;j++){
      const cellRow=Math.min(grid-1,Math.floor(j*step/cellH))*grid,row=j*columns;
      for(let i=0;(i+1)*step<sourceWidth;i++){
        const here=luma[row+i];
        if(abs(here-luma[row+i+1])+abs(here-luma[row+columns+i])>48)density[cellRow+cellOf[i]]++;
      }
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
  function* attempts(frame,primary,thorough,smoothFirst){
    // Large screen photos frequently need smoothing. A hit here still has to
    // pass verification in the original primary view and the fine source.
    if(smoothFirst)yield {image:smooth(primary),inversion:"attemptBoth"};
    yield {image:primary,inversion:"attemptBoth"};
    if(!thorough)return;
    const focus=focusRegion(primary);
    const toFrame=region=>region&&({x:Math.floor(region.x/primary.scale),y:Math.floor(region.y/primary.scale),
      width:Math.min(frame.width-Math.floor(region.x/primary.scale),Math.ceil(region.width/primary.scale)),
      height:Math.min(frame.height-Math.floor(region.y/primary.scale),Math.ceil(region.height/primary.scale))});
    const focused=toFrame(focus);
    // Ordered by measured recovery rate per cost on synthetic screen photos.
    if(!smoothFirst)yield {image:smooth(primary)};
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
  // Native-scale tiles of the finer view (each at most `size` px). Codes that
  // need this pass are small, so a narrow `overlap` keeps any of them whole.
  function* tiles(source,size=1024,overlap=160){
    const starts=length=>{
      if(length<=size)return [0];
      const count=Math.ceil((length-size)/(size-overlap))+1;
      return Array.from({length:count},(_,index)=>Math.round(index*(length-size)/(count-1)));
    };
    for(const y of starts(source.height))for(const x of starts(source.width))
      yield resample(source,{x,y,width:Math.min(size,source.width),height:Math.min(size,source.height)},Infinity);
  }
  // The live camera uses a cheaper per-frame check and can retry on its next
  // frame. Imported photos must verify even weak contrast with jsQR.
  function structured(image,found,minimum=120){
    const keep=masked(image,found.map(code=>code.box)),width=image.width,luma=index=>keep[index]*0.299+keep[index+1]*0.587+keep[index+2]*0.114;
    let edges=0;
    for(let y=0;y+1<image.height;y++)for(let x=0;x+1<width;x++){
      const index=(y*width+x)*4,here=luma(index);
      if(Math.abs(here-luma(index+4))>64||Math.abs(here-luma(index+width*4))>64){if(++edges>=minimum)return true;}
    }
    return false;
  }
  // The photo's own noise level: five times the median luma step between
  // horizontal neighbours (about 3.4 standard deviations of sensor-noise
  // steps), never below 24, the least contrast the decoder separates. A clean
  // picture keeps 24, so a low-contrast code still counts; noise does not.
  function noiseThreshold(image){
    const data=image.data,width=image.width,histogram=new Uint32Array(256),luma=index=>data[index]*0.299+data[index+1]*0.587+data[index+2]*0.114;
    const {abs,min,round}=Math;let total=0;
    for(let y=0;y<image.height;y++)for(let x=0;x+1<width;x++){const index=(y*width+x)*4;histogram[min(255,round(abs(luma(index)-luma(index+4))))]++;total++;}
    let seen=0,median=0;
    while(median<255&&(seen+=histogram[median])*2<total)median++;
    return Math.max(24,5*median);
  }
  // Small, isolated clusters of luma steps above the noise level (32px cells
  // with enough of them): candidates for a code too small to read at this
  // scale, including low-contrast ones. Clusters wider than maxSide cells are
  // codes readable here, not candidates. Densest first, at most `limit`, in
  // this image's pixels.
  function hotspots(image,{cell=32,threshold=noiseThreshold(image),minimum=8,maxSide=6,limit=SPOT_LIMIT}={}){
    const width=image.width,height=image.height,columns=Math.ceil(width/cell),rows=Math.ceil(height/cell),data=image.data;
    const counts=new Uint32Array(columns*rows),luma=index=>data[index]*0.299+data[index+1]*0.587+data[index+2]*0.114;
    const abs=Math.abs,cellOf=new Int32Array(width);for(let x=0;x<width;x++)cellOf[x]=Math.floor(x/cell);
    for(let y=0;y+1<height;y++){
      const row=Math.floor(y/cell)*columns;
      for(let x=0;x+1<width;x++){
        const index=(y*width+x)*4,here=luma(index);
        if(abs(here-luma(index+4))>threshold||abs(here-luma(index+width*4))>threshold)counts[row+cellOf[x]]++;
      }
    }
    const seen=new Uint8Array(counts.length),spots=[];
    for(let start=0;start<counts.length;start++){
      if(seen[start]||counts[start]<minimum)continue;
      seen[start]=1;
      let left=columns,top=rows,right=-1,bottom=-1,edges=0,cells=0;const stack=[start];
      while(stack.length){
        const at=stack.pop(),cx=at%columns,cy=Math.floor(at/columns);
        edges+=counts[at];cells++;left=Math.min(left,cx);right=Math.max(right,cx);top=Math.min(top,cy);bottom=Math.max(bottom,cy);
        for(const [nx,ny] of [[cx-1,cy],[cx+1,cy],[cx,cy-1],[cx,cy+1]]){
          const next=ny*columns+nx;
          if(nx>=0&&ny>=0&&nx<columns&&ny<rows&&!seen[next]&&counts[next]>=minimum){seen[next]=1;stack.push(next);}
        }
      }
      if(right-left+1>maxSide||bottom-top+1>maxSide)continue;
      spots.push({x:left*cell,y:top*cell,width:Math.min(width,(right+1)*cell)-left*cell,height:Math.min(height,(bottom+1)*cell)-top*cell,density:edges/cells});
    }
    return spots.sort((a,b)=>b.density-a.density).slice(0,limit).map(({x,y,width,height})=>({x,y,width,height}));
  }
  // Conservative duration of the next synchronous decoder step on `image`,
  // given the slowest measured rate (ms per pixel) and longest step so far.
  const stepEstimate=(image,rate,longest)=>{
    const pixels=image.width*image.height;
    return Math.max(STEP_FLOOR_MS,STEP_SAFETY*longest,rate?STEP_SAFETY*rate*pixels:pixels*STEP_MS_PER_MEGAPIXEL/1e6);
  };
  // One macrotask yield; the handle is released once it fires.
  const tick=()=>new Promise(resolve=>{const id=setTimeout(()=>{clearTimeout(id);resolve();},0);});
  const clock=()=>{const performance=global.performance;return performance&&performance.now?performance.now():Date.now();};
  function checkDeadline(deadline,at=clock()){
    if(at>=deadline)throw failure("qr_timeout");
  }
  const CANCELLED={};
  // Shared by the worker and the main-thread fallback. The ladder gets 60%
  // of the remaining budget. Serial decoding starts a synchronous read only
  // if its estimate fits: the prior worst case until a step has been measured,
  // then the slowest measured rate for this view's size (at least the longest
  // step so far).
  // `fine` is an optional higher-resolution view of the same picture (frame
  // coordinates via its scale): after a hit it is re-read in native-scale
  // tiles so a code too small for the working frame cannot hide.
  async function search(frame,{thorough=false,known=[],fine=null,extra=[],readers=[],budgetMs=BUDGET_MS,now=clock,deadline=now()+budgetMs,pause=tick,alive=()=>true}={}){
    const start=now(),found=known.map(code=>Object.assign({},code)),scanned=new WeakMap();
    const ladderDeadline=start+(deadline-start)*0.6;
    let longest=0,rate=0;
    async function scanView(image,inversion,until,codes,reader){
      for(let pass=0;pass<4;pass++){
        if(!alive())throw CANCELLED;
        const estimate=readers.length?0:stepEstimate(image,rate,longest);
        if(thorough){
          checkDeadline(until,now()+estimate);
          await pause();
          if(!alive())throw CANCELLED;
        }
        const at=now();
        if(thorough)checkDeadline(until,at+estimate);
        const boxes=codes.map(code=>code.box);
        let pixels=masked(image,boxes);
        if(thorough)checkDeadline(until,now()+estimate);
        let result;
        if(reader){
          result=await reader(image,pixels);
          // A failed helper may have already taken ownership of the pixels.
          if(result===undefined&&!pixels.byteLength)pixels=masked(image,boxes);
          checkDeadline(deadline,now());
        }
        if(result===undefined){
          result=global.jsQR(pixels,image.width,image.height,{inversionAttempts:inversion});
        }
        if(thorough){
          const finished=now();
          checkDeadline(deadline,finished);
          longest=Math.max(longest,finished-at);rate=Math.max(rate,(finished-at)/(image.width*image.height));
        }
        if(!result)return;
        const text=decodedText(result);
        if(codes.length&&codes[0].text!==text)throw failure("qr_multiple");
        codes.push({text,box:boxOf(result,image)});
      }
    }
    try{
      const primary=resample(frame,wholeOf(frame),1024);
      if(!found.length){
        for(const attempt of attempts(frame,primary,thorough,thorough&&Boolean(fine))){
          await scanView(attempt.image,attempt.inversion||"dontInvert",ladderDeadline,found);
          scanned.set(attempt.image,found.length);
          if(found.length)break;
        }
        // A code too small for every ladder view may still be readable in a
        // full-resolution source crop.
        if(!found.length&&thorough)for(const image of extra){
          await scanView(image,"dontInvert",deadline,found);
          scanned.set(image,found.length);
          if(found.length)break;
        }
        if(!found.length){
          if(thorough)checkDeadline(deadline,now());
          return null;
        }
      }
      // A view is verified only if it was scanned with every code found so far
      // masked: several unmasked codes can stop jsQR reading any of them.
      // With parallel readers the working frame is read as overlapping tiles
      // rather than one large view: on a noisy photo that single call outlasted
      // all other checks. A code too large to lie within one tile is still
      // read in primary. Serial reading keeps the one view (less total work).
      // `extra` are full-resolution source crops of small suspicious regions.
      function* checks(){
        yield primary;
        if(thorough)yield* readers.length?tiles(frame):[frame];
        for(const [fx,fy] of [[0,0],[0.4,0],[0,0.4],[0.4,0.4]])
          yield resample(primary,{x:Math.floor(primary.width*fx),y:Math.floor(primary.height*fy),width:Math.round(primary.width*0.6),height:Math.round(primary.height*0.6)},Infinity);
        if(thorough&&fine)yield* tiles(fine);
        if(thorough)yield* extra;
      }
      if(readers.length){
        // Each parallel sweep starts with identical masks. A newly found copy
        // may reveal another payload in a previously unreadable view.
        for(;;){
          const remaining=checks(),additional=[];
          await Promise.all(readers.map(async reader=>{
            for(const image of remaining){
              if(scanned.get(image)===found.length)continue;
              const local=found.slice();
              await scanView(image,"dontInvert",deadline,local,reader);
              if(local.length===found.length)scanned.set(image,found.length);
              else additional.push(...local.slice(found.length));
            }
          }));
          if(!additional.length)break;
          found.push(...additional);
        }
      }else{
        for(const image of checks()){
          if(scanned.get(image)===found.length)continue;
          if(!thorough&&!structured(image,found))continue;
          await scanView(image,"dontInvert",deadline,found);
          scanned.set(image,found.length);
        }
      }
      if(thorough)checkDeadline(deadline,now());
      return found[0].text;
    }catch(error){
      if(error===CANCELLED)return null;
      if(thorough)checkDeadline(deadline,now());
      throw error;
    }
  }
  // Worker mode: decode one imported picture off the main thread. The page
  // terminates this worker at its deadline or when the scanner closes.
  if(typeof document==="undefined"&&typeof importScripts==="function"){
    importScripts("qr-decoder.js");
    function verificationReader(worker){
      let failed=false,pending=null;
      const finish=value=>{if(pending)pending(value);pending=null;};
      worker.onmessage=event=>finish(event.data.result);
      worker.onerror=event=>{event.preventDefault();failed=true;finish(undefined);};
      return (image,pixels)=>{
        if(failed)return undefined;
        return new Promise(resolve=>{
          pending=resolve;
          try{worker.postMessage({tile:true,buffer:pixels.buffer,width:image.width,height:image.height},[pixels.buffer]);}
          catch{failed=true;finish(undefined);}
        });
      };
    }
    self.onmessage=async({data})=>{
      if(data.tile){
        try{
          const result=global.jsQR(new Uint8ClampedArray(data.buffer),data.width,data.height,{inversionAttempts:"dontInvert"});
          self.postMessage({result});
        }catch{self.postMessage({});}
        return;
      }
      const helpers=[];
      try{
        const frame=view({width:data.width,height:data.height,data:new Uint8ClampedArray(data.buffer)});
        const fine=data.fine?view({width:data.fine.width,height:data.fine.height,data:new Uint8ClampedArray(data.fine.buffer)},data.fine.width/data.width):null;
        const extra=(data.spots||[]).map(spot=>view({width:spot.width,height:spot.height,data:new Uint8ClampedArray(spot.buffer)},spot.scale,spot.x,spot.y));
        // performance.now() has a different zero in each worker. Translate
        // the page deadline so script loading and message transit count too.
        const origin=global.performance.timeOrigin;
        const deadline=Number.isFinite(origin)&&Number.isFinite(data.deadlineEpoch)?
          data.deadlineEpoch-origin:clock()+data.budgetMs;
        checkDeadline(deadline);
        const readers=[];
        if(fine&&typeof global.Worker==="function"){
          // At most four views in flight. Engines without nested workers
          // use the identical serial checks in the import worker.
          const cores=global.navigator.hardwareConcurrency||1;
          for(let i=0;i<Math.min(4,cores-1);i++){
            let worker;
            try{worker=new global.Worker(global.location.href);}catch{break;}
            helpers.push(worker);
            readers.push(verificationReader(worker));
          }
        }
        self.postMessage({text:await search(frame,{thorough:true,known:data.known||[],fine,extra,readers,deadline,pause:async()=>{}})});
      }catch(error){self.postMessage({code:error.code||"qr_read"});}
      finally{for(const helper of helpers)helper.terminate();}
    };
    return;
  }
  const workerUrl=global.document&&global.document.currentScript&&global.document.currentScript.src||"";
  const nativeBox=value=>{const b=value.boundingBox;return b?{left:b.x-4,top:b.y-4,right:b.x+b.width+4,bottom:b.y+b.height+4}:{left:0,top:0,right:0,bottom:0};};
  async function detectNative(detector,source){
    if(!detector)return [];
    let timer=null;
    try{
      const values=await Promise.race([detector.detect(source),new Promise(resolve=>{timer=setTimeout(()=>resolve(null),DETECT_MS);})]);
      return Array.isArray(values)?values.filter(value=>typeof value.rawValue==="string"&&value.rawValue&&!value.rawValue.includes("�")):[];
    }catch{return [];/* native API may be incomplete; use the bundled decoder */}
    finally{clearTimeout(timer);}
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
    return search(view(context.getImageData(0,0,canvas.width,canvas.height)),Object.assign({},options,{known}));
  }
  function coverRegion(width, height, targetWidth, targetHeight) {
    if (![width,height,targetWidth,targetHeight].every(value => Number.isFinite(value) && value > 0)) throw failure("qr_read");
    const scale = Math.max(targetWidth/width, targetHeight/height);
    const visibleWidth = targetWidth/scale, visibleHeight = targetHeight/scale;
    return {x:(width-visibleWidth)/2, y:(height-visibleHeight)/2, width:visibleWidth, height:visibleHeight};
  }
  const fit=(width,height,edge)=>{const scale=Math.min(1,edge/Math.max(width,height));return {width:Math.max(1,Math.round(width*scale)),height:Math.max(1,Math.round(height*scale))};};
  const aborted=()=>Object.assign(new Error("Scanner closed"),{name:"AbortError"});
  // The App's camera permission owner for an explicit scan: the Android Host
  // bridge, or the App's bundled public Remote page (Pure K assistance). Absent
  // elsewhere; Host and Remote never share one.
  const cameraProvider=method=>{
    for(const platform of [window.BilikaraAndroidPlatform,window.BilikaraRemoteCamera])
      if(platform&&typeof platform[method]==="function")return platform;
    return null;
  };
  // present(): whether the scan view is still usable (on screen, not covered,
  // inert or in the background); onAway() hears that a camera was released
  // because it was not, and onLive() that a camera is attached.
  function create({video,onDecode,onError,present,onAway,onLive}){
    let generation=0,stream=null,frame=null,reader=null,objectUrl=null,lastFrame=0,cancelCamera=null;
    // Pending import steps of the current generation; closing or a new import
    // settles every one of them (AbortError) so no caller waits forever.
    const pending=new Set();
    const canvas=document.createElement("canvas");
    let detector=null,detectorRead=false;
    function nativeDetector(){
      if(detectorRead)return detector;detectorRead=true;
      const data=document.documentElement&&document.documentElement.dataset;
      const userAgent=String(navigator.userAgent||"");
      const embeddedAndroid=(data&&data.nativeHost==="true"&&data.hostPlatform==="android")
        || (/Android/i.test(userAgent)&&/\bwv\b/i.test(userAgent));
      // Some Android WebViews expose BarcodeDetector but its JNI provider
      // crashes the process when the embedding app has no GMS metadata. A JS
      // catch cannot recover that failure. Use the existing local pixel decoder
      // there, and never bind any native detector during page initialization.
      if(!embeddedAndroid)try{if(window.BarcodeDetector)detector=new BarcodeDetector({formats:["qr_code"]});}catch{/* bundled fallback */}
      return detector;
    }
    const current=ticket=>ticket===generation;
    const waitingForAndroidPermission=()=>{const data=document.documentElement&&document.documentElement.dataset;
      const android=Boolean(data&&data.nativeHost==="true"&&data.hostPlatform==="android")||cameraProvider("requestCameraPermission")!==null;
      return android&&cancelCamera!==null&&stream===null;};
    function stop(){
      generation++;if(frame!==null)cancelAnimationFrame(frame);frame=null;
      const canceled=aborted();
      if(cancelCamera)cancelCamera(canceled);cancelCamera=null;
      for(const cancel of Array.from(pending))cancel();pending.clear();
      if(stream)stream.getTracks().forEach(track=>track.stop());stream=null;
      if(video){video.pause();video.srcObject=null;video.hidden=true;}
      if(reader){reader.onload=null;reader.onerror=null;reader.src="";reader=null;}
      if(objectUrl)URL.revokeObjectURL(objectUrl);objectUrl=null;
    }
    // Awaits one import step for `ticket` until the import deadline. Closing or
    // a newer import settles it with AbortError; a value arriving afterwards is
    // handed to `late` (e.g. to close a bitmap) and never used.
    function guard(ticket,promise,deadline,late){
      return new Promise((resolve,reject)=>{
        let settled=false,timer=null;
        const finish=(settle,value)=>{if(settled)return;settled=true;clearTimeout(timer);pending.delete(cancel);settle(value);};
        const cancel=()=>finish(reject,aborted());
        const timeout=()=>finish(reject,failure("qr_timeout"));
        Promise.resolve(promise).then(value=>{
          if(!settled&&current(ticket)&&clock()<deadline){finish(resolve,value);return;}
          if(late)late(value);
          if(!current(ticket))cancel();else timeout();
        },error=>{if(clock()>=deadline)timeout();else finish(reject,error);});
        if(!current(ticket)){cancel();return;}
        const remaining=deadline-clock();
        if(remaining<=0){timeout();return;}
        pending.add(cancel);
        timer=setTimeout(timeout,remaining);
      });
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
      // A code read while the view was covered or left is never handed over.
      if(present&&!present()){stop();if(onAway)onAway();return true;}
      stop();await onDecode(raw);return true;
    }
    // The App asks its own Activity for the camera permission before the WebView
    // opens the camera, so a refusal, a "don't ask again" state or a separate
    // system camera switch is reported instead of a silent or generic
    // getUserMedia failure. Pending while the system request is shown (the
    // visibility handlers keep it), cancelled by stop(). A request still open
    // from an earlier scan is reported; any other bridge failure leaves the
    // decision to the WebView's own permission request.
    async function permit(ticket,platform){
      let answer=null;
      try{answer=await Promise.race([platform.requestCameraPermission(),new Promise((_,reject)=>{cancelCamera=reject;})]);}
      catch(error){
        if(error&&error.name==="AbortError"||!current(ticket))throw aborted();
        if(error&&error.code==="permission_request_busy")throw failure("camera_busy");
        return;
      }
      if(!current(ticket))throw aborted();
      const state=answer&&answer.state;
      if(["denied","blocked","unavailable"].includes(state))throw failure(`camera_${state}`);
      // The reply can precede the page becoming visible again after the system
      // request; open the camera only once it is visible. A page still hidden
      // after the bound is a real background exit.
      if(document.hidden&&!await new Promise((resolve,reject)=>{
        const done=value=>{document.removeEventListener("visibilitychange",check);clearTimeout(timer);resolve(value);};
        const check=()=>{if(!document.hidden)done(true);};
        const timer=setTimeout(()=>done(false),15000);
        cancelCamera=error=>{document.removeEventListener("visibilitychange",check);clearTimeout(timer);reject(error);};
        document.addEventListener("visibilitychange",check);
      }))throw aborted();
    }
    async function camera(){
      stop();const ticket=generation;
      if(!window.isSecureContext||!navigator.mediaDevices||!navigator.mediaDevices.getUserMedia)throw failure("camera_secure");
      // Without the bridge the camera request starts synchronously, as before.
      const platform=cameraProvider("requestCameraPermission");
      if(platform){
        try{await permit(ticket,platform);}
        catch(error){if(!current(ticket))return;stop();if(error&&error.name==="AbortError")return;throw error;}
        finally{if(current(ticket))cancelCamera=null;}
      }
      let timer;
      try{
        const request=navigator.mediaDevices.getUserMedia({audio:false,video:{facingMode:{ideal:"environment"}}});
        request.then(value=>{if(!current(ticket))value.getTracks().forEach(t=>t.stop());},()=>{});
        const value=await Promise.race([request,new Promise((_,reject)=>{cancelCamera=reject;timer=setTimeout(()=>reject(failure("camera_permission")),30000);})]);
        if(!current(ticket)){value.getTracks().forEach(t=>t.stop());return;}
        // A permission Activity may hide Android's WebView. Preserve its pending
        // result, but never attach or retain a camera after a real background exit.
        // The same holds for a scan view that left the screen while waiting.
        if(document.hidden||present&&!present()){value.getTracks().forEach(t=>t.stop());stop();if(onAway)onAway();return;}
        stream=value;video.srcObject=value;video.hidden=false;
        // Watch the view from the moment the camera is held: a cover or exit
        // while the preview is still starting stops it too, and stop() ends a
        // play() that never settles.
        if(onLive)onLive();
        await Promise.race([video.play(),new Promise((_,reject)=>{cancelCamera=reject;})]);
        if(!current(ticket))return;
        cancelCamera=null;
        if(present&&!present()){stop();if(onAway)onAway();return;}
        async function scan(time){
          frame=null;if(!current(ticket))return;
          try{if(time-lastFrame>=400&&video.readyState>=2){lastFrame=time;
            // Every decode tick re-checks that the view is still usable.
            if(present&&!present()){stop();if(onAway)onAway();return;}
            paint(video,video.videoWidth,video.videoHeight,coverRegion(video.videoWidth,video.videoHeight,video.clientWidth||video.videoWidth,video.clientHeight||video.videoHeight));if(await deliver(ticket))return;}}
          catch(error){if(current(ticket)){stop();onError(error);}return;}
          if(current(ticket))frame=requestAnimationFrame(scan);
        }
        frame=requestAnimationFrame(scan);
      }catch{
        // Browser DOMException codes (e.g. NotFoundError = 8) are not
        // scanner message keys. Keep the image-import recovery visible.
        if(current(ticket)){stop();throw failure("camera_permission");}
      }
      finally{clearTimeout(timer);if(current(ticket))cancelCamera=null;}
    }
    // Each import paints on its own canvas, so a late step of an older import
    // can never write into a newer one.
    function pixels(source,width,height){
      const surface=document.createElement("canvas");surface.width=width;surface.height=height;
      const context=surface.getContext("2d",{willReadFrequently:true});context.imageSmoothingEnabled=true;context.imageSmoothingQuality="high";
      context.fillStyle="#fff";context.fillRect(0,0,width,height);context.drawImage(source,0,0,width,height);
      return {surface,image:context.getImageData(0,0,width,height)};
    }
    // Full-resolution crops of the source around fine-view hotspots, as views
    // of the working frame (view px per frame px = source/frame width).
    async function sourceSpots(ticket,file,image,size,fine,fineSize,workSize,deadline){
      const {width,height}=size;
      if(!fine||fineSize.width>=width)return [];
      const ratio=width/fineSize.width,frameScale=width/workSize.width,spots=[];
      for(const spot of hotspots(fine.image)){
        checkDeadline(deadline);
        const edge=Math.min(SPOT_MAX,width,height,Math.max(SPOT_MIN,Math.ceil(Math.max(spot.width,spot.height)*ratio)+2*SPOT_PAD));
        const sx=Math.max(0,Math.min(width-edge,Math.round((spot.x+spot.width/2)*ratio-edge/2)));
        const sy=Math.max(0,Math.min(height-edge,Math.round((spot.y+spot.height/2)*ratio-edge/2)));
        const surface=document.createElement("canvas");surface.width=edge;surface.height=edge;
        const context=surface.getContext("2d",{willReadFrequently:true});context.fillStyle="#fff";context.fillRect(0,0,edge,edge);
        if(width*height<=FULL_DECODE_PIXELS)context.drawImage(image,sx,sy,edge,edge,0,0,edge,edge);
        else{
          // Never expand a very large source: decode only the cropped region.
          if(typeof global.createImageBitmap!=="function")break;
          const crop=await guard(ticket,global.createImageBitmap(file,sx,sy,edge,edge),deadline,late=>{if(late&&late.close)late.close();});
          try{context.drawImage(crop,0,0);}finally{if(crop.close)crop.close();}
        }
        spots.push({surface,image:context.getImageData(0,0,edge,edge),scale:frameScale,x:sx/frameScale,y:sy/frameScale});
      }
      return spots;
    }
    // Resolves to the text, null when nothing was found, or undefined when no
    // worker could start (the caller then decodes on the main thread).
    function inWorker(ticket,work,fine,spots,known,deadline){
      if(!workerUrl||typeof global.Worker!=="function")return Promise.resolve(undefined);
      let instance;try{instance=new global.Worker(workerUrl);}catch{return Promise.resolve(undefined);}
      const started=new Promise((resolve,reject)=>{
        const at=clock();
        checkDeadline(deadline,at);
        instance.onmessage=({data})=>data.code?reject(failure(data.code)):resolve(data.text===undefined?null:data.text);
        instance.onerror=event=>{if(event.preventDefault)event.preventDefault();resolve(undefined);};
        const transfer=[work.data.buffer];if(fine)transfer.push(fine.data.buffer);
        for(const spot of spots)transfer.push(spot.image.data.buffer);
        const origin=global.performance&&global.performance.timeOrigin;
        instance.postMessage({width:work.width,height:work.height,buffer:work.data.buffer,
          fine:fine?{width:fine.width,height:fine.height,buffer:fine.data.buffer}:null,
          spots:spots.map(({image,scale,x,y})=>({width:image.width,height:image.height,buffer:image.data.buffer,scale,x,y})),known,budgetMs:deadline-at,
          deadlineEpoch:Number.isFinite(origin)?origin+deadline:null},transfer);
      });
      // The import deadline (or close) terminates the worker even inside a
      // decoder call that never returns.
      return guard(ticket,started,deadline).finally(()=>{
        instance.onmessage=null;instance.onerror=null;instance.terminate();
      });
    }
    async function file(file){
      stop();const ticket=generation;
      let deadline=clock()+IMPORT_MS;
      if(!file||(file.type&&!file.type.startsWith("image/")))throw failure("qr_read");
      if(file.size>MAX_IMAGE_BYTES)throw failure("qr_too_large");
      const image=new Image();reader=image;objectUrl=URL.createObjectURL(file);
      let bitmap=null;
      try{
        await guard(ticket,new Promise((resolve,reject)=>{image.onload=resolve;image.onerror=()=>reject(failure("qr_read"));image.src=objectUrl;}),deadline);
        const width=image.naturalWidth,height=image.naturalHeight;
        if(!width||!height)throw failure("qr_read");
        if(width*height>MAX_IMAGE_PIXELS)throw failure("qr_too_large");
        const fineSize=fit(width,height,FINE_EDGE),workSize=fit(width,height,WORK_EDGE);
        // Decode the source once, at most FINE_EDGE, where the engine can
        // resize while decoding. Without that, only moderate sources are drawn
        // at full size; larger ones are refused instead of risking OOM.
        if(fineSize.width<width&&typeof global.createImageBitmap==="function"){
          try{bitmap=await guard(ticket,global.createImageBitmap(file,{resizeWidth:fineSize.width,resizeHeight:fineSize.height,resizeQuality:"high"}),deadline,late=>{if(late&&late.close)late.close();});}
          catch(error){if(error.name==="AbortError"||error.code==="qr_timeout")throw error;bitmap=null;}
        }
        if(!bitmap&&width*height>FULL_DECODE_PIXELS)throw failure("qr_too_large");
        const source=bitmap||image;
        const work=pixels(source,workSize.width,workSize.height);
        const fine=fineSize.width>workSize.width?pixels(source,fineSize.width,fineSize.height):null;
        if(bitmap){bitmap.close();bitmap=null;}
        const spots=await sourceSpots(ticket,file,image,{width,height},fine,fineSize,workSize,deadline);
        const known=await guard(ticket,nativeKnown(nativeDetector(),work.surface),deadline);
        // The import deadline is the only cutoff: decoding may use all of it.
        checkDeadline(deadline);
        let raw=await inWorker(ticket,work.image,fine&&fine.image,spots,known,deadline);
        if(raw===undefined){
          checkDeadline(deadline);
          // No worker: decode on the page. Buffers may already have been
          // transferred, so read them again from this import's canvases.
          const reread=entry=>entry.surface.getContext("2d",{willReadFrequently:true}).getImageData(0,0,entry.surface.width,entry.surface.height);
          const fineView=fine?view(reread(fine),fineSize.width/workSize.width):null;
          const extra=spots.map(spot=>view(reread(spot),spot.scale,spot.x,spot.y));
          raw=await guard(ticket,search(view(reread(work)),{thorough:true,known,fine:fineView,extra,deadline,alive:()=>current(ticket)}),deadline);
        }
        if(!current(ticket))return;
        checkDeadline(deadline);
        if(!raw)throw failure("qr_not_found");
        if(raw.length>12000)throw failure("qr_read");
        stop();checkDeadline(deadline);await onDecode(raw);
      }catch(error){
        if(current(ticket))checkDeadline(deadline);
        throw error;
      }finally{
        if(bitmap&&bitmap.close)bitmap.close();
        if(current(ticket))stop();
      }
    }
    // The system photo capture (no live camera) asks the same way first, so a
    // refusal is reported instead of an empty picker result. It holds no stream.
    async function permission(){
      stop();const ticket=generation;const platform=cameraProvider("requestCameraPermission");
      if(!platform)return;
      try{await permit(ticket,platform);}
      catch(error){if(!current(ticket)||error&&error.name==="AbortError")throw aborted();stop();throw error;}
      finally{if(current(ticket))cancelCamera=null;}
      if(!current(ticket))throw aborted();
    }
    const streaming=()=>stream!==null;
    // A camera request still pending (not an Android permission dialog).
    const requesting=()=>stream===null&&cancelCamera!==null&&!waitingForAndroidPermission();
    return Object.freeze({camera,file,stop,permission,waitingForAndroidPermission,streaming,requesting});
  }
  // The same acquisition surface is mounted by mobile Host and Remote.
  // A live camera is optional; HTTP uses the system picture/capture picker.
  function surface({root,prefix,translate,onDecode,onError,onCamera,onFile}){
    root.classList.add("ktv-scan-view");
    root.innerHTML=`<video id="${prefix}-camera-preview" playsinline muted hidden></video>
      <button type="button" id="${prefix}-capture" class="ktv-scan-capture" data-i18n-aria-label="ktv.camera"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M8 4H4v4m12-4h4v4M4 16v4h4m12-4v4h-4M8 8h3v3H8zm5 0h3v3h-3zm-5 5h3v3H8zm5 0h3v3h-3z"/></svg></button>
      <button type="button" id="${prefix}-import" class="ktv-scan-gallery" data-i18n-aria-label="cast.import"><svg viewBox="0 0 24 24" aria-hidden="true"><rect x="3" y="3" width="18" height="18" rx="3"/><circle cx="8" cy="8" r="1.5"/><path d="m4 17 5-5 4 4 3-3 5 5"/></svg></button>
      <button type="button" id="${prefix}-camera-settings" class="ktv-scan-settings" hidden></button>
      <input id="${prefix}-image-input" type="file" accept="image/*" hidden>
      <input id="${prefix}-capture-input" type="file" accept="image/*" capture="environment" hidden>`;
    const video=root.querySelector("video"),gallery=root.querySelector(".ktv-scan-gallery"),capture=root.querySelector(".ktv-scan-capture");
    const imageInput=root.querySelector(`#${prefix}-image-input`),captureInput=root.querySelector(`#${prefix}-capture-input`);
    const settings=root.querySelector(".ktv-scan-settings");
    // The live camera belongs to the scan view while the user can see and use
    // it. Leaving it (scrolled out of its panel, an ancestor hidden, invisible
    // or inert, a modal or native layer above it, the page in the background)
    // stops the tracks at once; the same view becoming usable again asks for
    // the camera through its own capture action. stop() (closing a panel, a new
    // session) always ends that return; suspend() keeps it (background pauses).
    let resume=false,watching=null,pendingCheck=0;
    // The view's area inside the viewport and every clipping ancestor, or null
    // when it is not rendered, invisible or clipped to nothing (touching an
    // edge counts as nothing).
    const visibleArea=()=>{
      if(!root.isConnected||!root.getClientRects().length||getComputedStyle(root).visibility!=="visible")return null;
      const box=root.getBoundingClientRect();
      let top=Math.max(box.top,0),bottom=Math.min(box.bottom,window.innerHeight),left=Math.max(box.left,0),right=Math.min(box.right,window.innerWidth);
      for(let node=root.parentElement;node&&node!==document.documentElement;node=node.parentElement){
        const style=getComputedStyle(node);
        if(/(auto|scroll|hidden|clip)/.test(style.overflowX+style.overflowY)){
          const clip=node.getBoundingClientRect();
          top=Math.max(top,clip.top);bottom=Math.min(bottom,clip.bottom);left=Math.max(left,clip.left);right=Math.min(right,clip.right);
        }
      }
      return bottom>top&&right>left?{top,bottom,left,right}:null;
    };
    // Usable now: the page is shown and hit-testing reaches the view in its
    // visible area. Hit-testing skips inert content and content below a modal
    // or other covering layer, whatever the stacking.
    const usable=()=>{
      if(document.hidden)return false;
      const area=visibleArea();if(!area)return false;
      const width=area.right-area.left,height=area.bottom-area.top;
      for(const [x,y]of [[0.5,0.5],[0.25,0.25],[0.75,0.25],[0.25,0.75],[0.75,0.75]]){
        const hit=document.elementFromPoint(area.left+width*x,area.top+height*y);
        if(hit&&(hit===root||root.contains(hit)))return true;
      }
      return false;
    };
    // Layer and attribute changes have no layout event; watch them only while
    // a camera runs or a return is pending.
    // Scrolling inside a panel past an edge the view only touched, and
    // resizing, are not intersection changes either.
    const watch=()=>{
      if(watching)return;
      watching=typeof MutationObserver==="function"?new MutationObserver(schedule):{disconnect(){}};
      if(watching.observe)watching.observe(document.documentElement,{subtree:true,attributes:true,attributeFilter:["inert","open","hidden","class","style"]});
      document.addEventListener("scroll",schedule,{capture:true,passive:true});window.addEventListener("resize",schedule);
    };
    const unwatch=()=>{
      if(!watching)return;watching.disconnect();watching=null;
      document.removeEventListener("scroll",schedule,{capture:true});window.removeEventListener("resize",schedule);
    };
    function schedule(){if(pendingCheck)return;pendingCheck=requestAnimationFrame(()=>{pendingCheck=0;check();});}
    const away=()=>{if(!scanner.streaming())return;scanner.stop();resume=true;watch();};
    // The return is consumed only when the capture action can actually start.
    function check(){
      if(scanner.streaming()){if(!usable())away();return;}
      if(!resume){if(!scanner.requesting())unwatch();return;}
      if(capture.disabled||!usable())return;
      resume=false;unwatch();capture.click();
    }
    const scanner=create({video,onDecode,onError,present:usable,onAway:()=>{resume=true;watch();},onLive:watch});
    if(typeof IntersectionObserver==="function")new IntersectionObserver(check).observe(root);
    document.addEventListener("visibilitychange",check);
    // Only a blocked camera (permanently refused or switched off) offers the
    // App's system settings page, and only where the App can open it.
    const settingsPage=()=>cameraProvider("openAppSettings");
    const live=()=>window.isSecureContext&&Boolean(navigator.mediaDevices)&&typeof navigator.mediaDevices.getUserMedia==="function";
    const localize=()=>{gallery.setAttribute("aria-label",translate("cast.import"));capture.setAttribute("aria-label",translate("ktv.camera"));settings.textContent=translate("ktv.cameraSettings");};
    localize();document.addEventListener("bilikara:i18n",localize);
    gallery.addEventListener("click",()=>{imageInput.value="";imageInput.click();});
    capture.addEventListener("click",onCamera);
    settings.addEventListener("click",async()=>{
      const platform=settingsPage();
      if(settings.disabled||!platform)return;
      settings.disabled=true;settings.setAttribute("aria-busy","true");
      try{await platform.openAppSettings();}
      catch{onError(failure("camera_settings"));}
      finally{settings.disabled=false;settings.removeAttribute("aria-busy");}
    });
    for(const input of[imageInput,captureInput])input.addEventListener("change",()=>{const file=input.files&&input.files[0];if(file)onFile(file,input);});
    return Object.freeze({...scanner,capture,gallery,video,imageInput,captureInput,live,
      // Releasing a busy capture action re-checks a pending return.
      setDisabled(value){gallery.disabled=value;capture.disabled=value;if(!value&&resume)schedule();},
      // Closing the panel, a new session or a decoded code: no return.
      stop(){resume=false;unwatch();scanner.stop();imageInput.value="";captureInput.value="";settings.hidden=true;},
      // A background pause: a running or requested camera comes back with the view.
      suspend(){
        const held=scanner.streaming()||scanner.requesting();
        scanner.stop();imageInput.value="";captureInput.value="";settings.hidden=true;
        if(held)resume=true;if(resume)watch();
      },
      file(selected){resume=false;unwatch();settings.hidden=true;return scanner.file(selected);},
      open(){
        resume=false;settings.hidden=true;
        const reveal=error=>{if(error&&error.code==="camera_blocked"&&settingsPage())settings.hidden=false;throw error;};
        if(live())return scanner.camera().catch(reveal);
        const pick=()=>{captureInput.value="";captureInput.click();};
        if(!cameraProvider("requestCameraPermission")){pick();return Promise.resolve();}
        return scanner.permission().then(()=>{
          // The picker needs this tap's user activation. After a system
          // permission dialog it has lapsed: ask for one more tap.
          if(navigator.userActivation&&navigator.userActivation.isActive===false)throw failure("camera_granted");
          pick();
        }).catch(reveal);
      }
    });
  }
  function validOfficial(raw){try{const u=new URL(raw);return ["http:","https:"].includes(u.protocol)
    &&(u.hostname==="wx.chunk.cn"&&u.pathname.replace(/\/$/,"")==="/projection/login"||u.hostname==="conn.dolphinstar.cn"&&u.pathname==="/Remote")
    &&!u.username&&!u.password&&!u.port&&!u.hash;}catch{return false;}}
  function classify(raw) {
    if (typeof raw !== 'string' || !raw.trim() || raw.length > 12000) return {kind:'invalid'};
    const trimmed = raw.trim();
    const value = trimmed.startsWith('conn.dolphinstar.cn/Remote?') ? 'https://' + trimmed : trimmed;
    const match = /^([a-z][a-z0-9+.-]*):/i.exec(value), scheme = match ? match[1].toLowerCase() : undefined;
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
    // Only LeBo's casting H5 page (host, default port, path and #/qrCode route)
    // is a cast handoff; any other hpplay page is an ordinary web link.
    const vendor = host === 'h5.hpplay.com.cn' && !url.port && url.pathname.replace(/\/+$/, '') === '/webapps/h5/mapp'
      && /^#\/qrCode(\?|$)/.test(url.hash) ? 'lebo' : undefined;
    // URL keeps these characters, but the system openers' stricter parsers
    // refuse them. The host stays as it is: an IPv6 address needs its brackets.
    const address = url.origin + url.href.slice(url.origin.length).replace(/[{}|^[\]]/g, character => encodeURIComponent(character));
    return {kind:'web', value:address, preview:url.origin, ...(vendor ? {vendor} : {})};
  }
  // A recognized third-party casting web page (LeBo's H5 page) that neither
  // Pure K pairing nor a direct DLNA address can use opens in the browser
  // instead of being submitted to the Host. Other links keep Rust validation.
  function webHandoff(raw) {
    const result = classify(raw);
    return result.kind === 'web' && result.vendor ? result : null;
  }
  function vendorHint(code) {
    return ['purek_qr_lebo','purek_qr_youzi','purek_qr_dangbei'].includes(code) ? 'cast.receiverError.'+code.slice(6) : '';
  }
  window.BilikaraKtvScanner=Object.freeze({create,surface,decode,search,hotspots,classifyRemoteTarget,limits:Object.freeze({MAX_IMAGE_BYTES,MAX_IMAGE_PIXELS,WORK_EDGE,FINE_EDGE,FULL_DECODE_PIXELS,BUDGET_MS,IMPORT_MS}),validOfficial,coverRegion,classify,webHandoff,vendorHint});
})();
