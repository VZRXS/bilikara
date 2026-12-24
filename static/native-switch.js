// iOS 17.4 and later draw the system switch for <input type="checkbox" switch>.
// Every other browser ignores the attribute and keeps the switch that
// ui-surfaces.css draws beside the input.
(() => {
  "use strict";
  const root = document.documentElement;
  const {userAgent = "", platform = "", maxTouchPoints = 0} = navigator;
  const ios = root.dataset.uiClient === "remote"
    ? /iP(?:hone|ad|od)/.test(userAgent) || (platform === "MacIntel" && maxTouchPoints > 1)
    : root.dataset.hostPlatform === "ios";
  if (ios && "switch" in HTMLInputElement.prototype) root.dataset.nativeSwitch = "true";
})();
