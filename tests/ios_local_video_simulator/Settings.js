// Native WK delivers the real page's requests to this fake Files provider.
(function () {
  "use strict";
  const picks = [];
  const finish = status => window.webkit.messageHandlers.filesTest.postMessage(status);
  window.filesFixture = request => {
    const reply = (data, code) => window.dispatchEvent(new CustomEvent("bilikara:local-video-reply", {
      detail: JSON.stringify({id:request.id, ok:!code, data, code}),
    }));
    if (request.op !== "pick") return finish("unexpected operation");
    picks.push(request);
    if (picks.length === 1) {
      window.dispatchEvent(new PageTransitionEvent("pagehide", {persisted: true}));
      window.dispatchEvent(new PageTransitionEvent("pageshow", {persisted: true}));
      return reply({grant:"late", name:"folder"});
    }
    if (picks.length === 2) return reply(null);
    if (picks.length === 3) {
      reply(null, "unavailable");
      return reply({grant:"late", name:"song.mp4", size:1});
    }
    reply({grant:"fresh", name:"song.mp4", size:42});
  };
  async function run() {
    const bridge = window.BilikaraLocalVideoPicker;
    if (await bridge.pick("folder") !== null) throw Error("retired selection accepted");
    if (await bridge.pick("folder") !== null) throw Error("cancellation lost");
    const code = await bridge.pick("file").catch(e => e.code);
    if (code !== "unavailable") throw Error("timeout lost its reason");
    const granted = await bridge.pick("file");
    if (granted.grant !== "fresh" || granted.size !== 42) throw Error("wrong offer");
    if (picks.length !== 4 || picks[1].kind !== "folder" || picks[3].kind !== "file" ||
        picks.some(p => Object.keys(p).length !== 3)) throw Error("wrong request");
    finish("ok");
  }
  run().catch(error => finish(String(error)));
})();
