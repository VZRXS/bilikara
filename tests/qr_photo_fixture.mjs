// Synthetic "phone photo of a screen" QR fixture: a dense code on a light card
// with mild perspective, a dim surround, screen-grid moiré near the module
// pitch, sensor noise and slight defocus. Deterministic for a given seed; no
// real photograph or receiver credential is involved.
import {createRequire} from 'node:module';
const qr=createRequire(import.meta.url)('../static/qrcode-generator.js');

function homography([[x0,y0],[x1,y1],[x2,y2],[x3,y3]]){
  const dx1=x1-x2,dx2=x3-x2,dy1=y1-y2,dy2=y3-y2,sx=x0-x1+x2-x3,sy=y0-y1+y2-y3,den=dx1*dy2-dx2*dy1;
  const g=(sx*dy2-dx2*sy)/den,h=(dx1*sy-sx*dy1)/den;
  return [x1-x0+g*x1,x3-x0+h*x3,x0,y1-y0+g*y1,y3-y0+h*y3,y0,g,h];
}
function invert([a,b,c,d,e,f,g,h]){
  return [e-f*h,c*h-b,b*f-c*e,f*g-d,a-c*g,c*d-a*f,d*h-e*g,b*g-a*h,a*e-b*d];
}

/** Codes: [{text, center:[fx,fy], fraction}] in fractions of the frame width/height. */
export function screenPhoto({width,height,codes,moire=0.16,noise=22,blur=1,seed=1,ecc='M'}){
  let state=seed;const random=()=>{state=(state*1103515245+12345)&0x7fffffff;return state/0x7fffffff;};
  const cards=codes.map(({text,center:[fx,fy],fraction})=>{
    const code=qr(0,ecc);code.addData(text);code.make();
    const modules=code.getModuleCount(),total=modules+8,side=width*fraction,cx=width*fx,cy=height*fy;
    const quad=[[cx-side/2,cy-side/2],[cx+side/2-side*0.02,cy-side/2+side*0.015],[cx+side/2-side*0.03,cy+side/2-side*0.03],[cx-side/2+side*0.04,cy+side/2]];
    return {code,modules,total,pitch:side/total,inverse:invert(homography(quad))};
  });
  const pitch=cards[0].pitch,luma=new Float32Array(width*height);
  for(let y=0;y<height;y++)for(let x=0;x<width;x++){
    let value=55+35*(y/height);
    for(const {code,modules,total,inverse:[A,B,C,D,E,F,G,H,I]} of cards){
      const w=G*x+H*y+I,u=(A*x+B*y+C)/w,v=(D*x+E*y+F)/w;
      if(u>=0&&u<1&&v>=0&&v<1){
        const mx=Math.floor(u*total)-4,my=Math.floor(v*total)-4;
        value=mx>=0&&my>=0&&mx<modules&&my<modules&&code.isDark(my,mx)?70:215;
      }
    }
    value*=1+moire*Math.sin(2*Math.PI*(x/(pitch*0.93)+y/(pitch*7.1)))*Math.sin(2*Math.PI*(y/(pitch*1.07)-x/(pitch*9.3)));
    luma[y*width+x]=value+(random()-0.5)*2*noise;
  }
  let source=luma;
  for(let pass=0;pass<blur;pass++){
    const out=new Float32Array(source.length);
    for(let y=0;y<height;y++)for(let x=0;x<width;x++){
      let sum=0,count=0;
      for(let dy=-1;dy<=1;dy++)for(let dx=-1;dx<=1;dx++){const yy=y+dy,xx=x+dx;if(yy>=0&&xx>=0&&yy<height&&xx<width){sum+=source[yy*width+xx];count++;}}
      out[y*width+x]=sum/count;
    }
    source=out;
  }
  const data=new Uint8ClampedArray(width*height*4);
  for(let i=0;i<source.length;i++){const v=source[i];data[i*4]=v;data[i*4+1]=v*0.98;data[i*4+2]=v*1.04;data[i*4+3]=255;}
  return {width,height,data,version:(cards[0].modules-17)/4};
}
