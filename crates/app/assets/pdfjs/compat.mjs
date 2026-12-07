// pdf.js 6.5 is built against JavaScript that shipped after Chromium 131: Uint8Array's toHex and
// toBase64 and their inverses, Map's getOrInsert and getOrInsertComputed, and Math.sumPrecise. The
// WebView2 runtime on a machine can be older than those, and there the pane died with "a.toHex is
// not a function" before it had drawn a page. They are filled in here, and this file is loaded first
// in both realms the viewer runs in: the page and the worker.
function fill(target, name, make) {
  if (typeof target[name] !== "function") {
    Object.defineProperty(target, name, { value: make(), writable: true, configurable: true });
  }
}

const bytes = Uint8Array.prototype;

fill(bytes, "toHex", () => function toHex() {
  let out = "";
  for (let i = 0; i < this.length; i += 1) out += this[i].toString(16).padStart(2, "0");
  return out;
});

fill(bytes, "toBase64", () => function toBase64() {
  let text = "";
  for (let i = 0; i < this.length; i += 1) text += String.fromCharCode(this[i]);
  return btoa(text);
});

fill(Uint8Array, "fromHex", () => function fromHex(text) {
  const out = new Uint8Array(Math.floor(text.length / 2));
  for (let i = 0; i < out.length; i += 1) out[i] = parseInt(text.slice(i * 2, i * 2 + 2), 16);
  return out;
});

fill(Uint8Array, "fromBase64", () => function fromBase64(text) {
  const binary = atob(text);
  const out = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) out[i] = binary.charCodeAt(i);
  return out;
});

// A key that is not there yet is set to the value given, or to what the function makes of the key,
// and the value the map holds is the answer either way.
for (const map of [Map.prototype, WeakMap.prototype]) {
  fill(map, "getOrInsert", () => function getOrInsert(key, value) {
    if (!this.has(key)) this.set(key, value);
    return this.get(key);
  });
  fill(map, "getOrInsertComputed", () => function getOrInsertComputed(key, compute) {
    if (!this.has(key)) this.set(key, compute(key));
    return this.get(key);
  });
}

if (typeof Math.sumPrecise !== "function") {
  Math.sumPrecise = function sumPrecise(values) {
    let sum = 0;
    let correction = 0;
    for (const value of values) {
      const next = sum + value;
      correction += Math.abs(sum) >= Math.abs(value) ? sum - next + value : value - next + sum;
      sum = next;
    }
    return sum + correction;
  };
}
