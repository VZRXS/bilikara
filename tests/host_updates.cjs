"use strict";
const assert=require("node:assert/strict");
const {create}=require("../static/host-updates.js");
(async()=>{
 const requests=[],calls=[];
 let fail=false,operation=6;
 const request=async(path,body)=>{
  requests.push({path,body});
  if(path.endsWith("/install"))return {operation:++operation,android_package:{sha256:"fixture"}};
  return {state:body.result==="failed"?"failed":"idle",message:body.result};
 };
 const android=create({platform:"android",request,android:{
  environment:async()=>({platform:"android",signature_status:"debug"}),
  installUpdate:async candidate=>{calls.push(candidate);if(fail)throw Error("native denial");return {result:"awaiting_user"};},
  updateOutcome:async()=>{calls.push("outcome");if(fail)throw Error("no answer");return {result:"installer"};},
 }});
 assert.equal(android.manualRelease,false);assert.equal(android.applyPrepared,undefined);
 assert.equal((await android.environment()).platform,"android");
 assert.equal((await android.install(false)).message,"awaiting_user");
 assert.deepEqual(requests.map(r=>r.path),["/api/app/update/install","/api/app/update/finish"]);
 assert.deepEqual(requests[1].body,{operation:7,result:"awaiting_user"});
 fail=true;await assert.rejects(android.install(true),/native denial/);
 assert.deepEqual(requests.at(-1).body,{operation:8,result:"failed"});
 // A page that was loaded during a download settles it once; its own is settled above.
 const before=requests.length;
 for(const status of [{state:"downloading",operation:8},{state:"available",operation:9},{state:"downloading"},undefined])assert.equal(await android.resume(status),undefined);
 assert.equal(requests.length,before);
 fail=false;assert.equal((await android.resume({state:"downloading",operation:9})).message,"installer");
 assert.equal(await android.resume({state:"downloading",operation:9}),undefined);
 assert.deepEqual(requests.slice(before).map(r=>r.body),[{operation:9,result:"installer"}]);
 fail=true;await assert.rejects(android.resume({state:"downloading",operation:10}),/no answer/);
 assert.deepEqual(requests.at(-1).body,{operation:10,result:"failed"});
 const desktopCalls=[];
 const desktop=create({platform:"desktop",request:()=>{throw Error("Desktop cannot use the APK route");},desktop:{
  startUpdate:async flag=>desktopCalls.push(["start",flag]),cancelUpdate:async()=>desktopCalls.push(["cancel"]),applyUpdate:async status=>desktopCalls.push(["apply",status.operation]),
 }});
 assert.equal(desktop.manualRelease,true);assert.equal(await desktop.environment(),undefined);
 await desktop.install(true);await desktop.cancel();await desktop.applyPrepared({state:"prepared",operation:9});
 assert.deepEqual(desktopCalls,[["start",true],["cancel"],["apply",9]]);
 const iosOpened=[];
 const ios=create({platform:"ios",request:()=>{throw Error("iOS must not request an installer");},ios:{
  openReleasePage:async url=>{iosOpened.push(url);return {opened:true};},
 }});
 assert.equal(ios.manualRelease,true);assert.equal(await ios.environment(),undefined);
 for(const operation of ["install","cancel","applyPrepared"])assert.equal(ios[operation],undefined,operation);
 await ios.openRelease("https://github.com/VZRXS/bilikara/releases/tag/v0.9.1-preview.2");
 assert.deepEqual(iosOpened,["https://github.com/VZRXS/bilikara/releases/tag/v0.9.1-preview.2"]);
 for(const url of ["https://example.org/", "http://github.com/VZRXS/bilikara/releases", "https://github.com/VZRXS/bilikara/releases/download/v0.9/app.ipa",
  "https://github.com/VZRXS/bilikara/releases?redirect=https://example.org/", "https://github.com/another/project/releases"]){
  await assert.rejects(ios.openRelease(url),/invalid_release_url/);
 }
 const failedIos=create({platform:"ios",ios:{openReleasePage:async()=>({opened:false})}});
 await assert.rejects(failedIos.openRelease("https://github.com/VZRXS/bilikara/releases"),/opener_failed/);
 assert.equal(iosOpened.length,1);
 const unavailable=create({platform:"android",request,android:null});
 await assert.rejects(unavailable.install(false),/adapter unavailable/);
 assert.equal(create({platform:"untrusted"}),null);
 console.log("PASS shared update actions retain separate desktop activation, Android consent and iOS release-page-only checks");
})().catch(error=>{console.error(error);process.exitCode=1;});
