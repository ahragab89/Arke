// pdf.js 6.5 is built against the byte-array helpers that shipped in Chromium 133: toHex,
// toBase64, and their inverses. The WebView2 runtime on a machine can be older than that, and there
// the document died with "a.toHex is not a function" before a page was drawn. They are filled in
// here, and this file is loaded first in both realms the viewer runs in: the page and the worker.
const proto = Uint8Array.prototype;

if (!proto.toHex) {
  Object.defineProperty(proto, "toHex", {
    value: function toHex() {
      let out = "";
      for (let i = 0; i < this.length; i += 1) out += this[i].toString(16).padStart(2, "0");
      return out;
    },
    writable: true,
    configurable: true,
  });
}

if (!proto.toBase64) {
  Object.defineProperty(proto, "toBase64", {
    value: function toBase64() {
      let text = "";
      for (let i = 0; i < this.length; i += 1) text += String.fromCharCode(this[i]);
      return btoa(text);
    },
    writable: true,
    configurable: true,
  });
}

if (!Uint8Array.fromHex) {
  Uint8Array.fromHex = function fromHex(text) {
    const out = new Uint8Array(Math.floor(text.length / 2));
    for (let i = 0; i < out.length; i += 1) out[i] = parseInt(text.slice(i * 2, i * 2 + 2), 16);
    return out;
  };
}

if (!Uint8Array.fromBase64) {
  Uint8Array.fromBase64 = function fromBase64(text) {
    const binary = atob(text);
    const out = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i += 1) out[i] = binary.charCodeAt(i);
    return out;
  };
}
