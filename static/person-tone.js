// Stable per-person colour tone for requester labels and session-user names.
// A pure function of the display name: the same person keeps one tone across
// queue, history and the session roster, and across restarts. Desktop Host CSS
// maps the tone to a theme palette; other clients ignore the attribute.
(function initPersonTone(globalScope) {
  const toneCount = 8;

  function personTone(name) {
    const text = String(name || "").trim();
    if (!text) return "";
    let hash = 0;
    for (const char of text) hash = (hash * 31 + char.codePointAt(0)) % 2147483647;
    return String(hash % toneCount);
  }

  function applyPersonTone(node, name) {
    if (!node) return;
    const tone = personTone(name);
    if (tone) {
      if (node.dataset.personTone !== tone) node.dataset.personTone = tone;
    } else if (node.hasAttribute("data-person-tone")) {
      node.removeAttribute("data-person-tone");
    }
  }

  globalScope.BilikaraPersonTone = Object.freeze({ toneCount, personTone, applyPersonTone });
})(typeof globalThis !== "undefined" ? globalThis : this);
