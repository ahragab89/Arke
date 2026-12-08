// Arke's PDF surface: pdf.js drawing the pages, and a toolbar built to match the one the
// Chromium viewer shows — page box with the count, zoom out / level / in, fit page, fit width,
// two pages, rotate, search with previous and next, and a thumbnails sidebar.
//
// The spread is ours, not pdf.js's: a row holds the lower page number on the right and the next
// one on its left, which is the order Arke already draws a spread in. The two pages of an opening
// touch — no gap, no shadow down the gutter — and full screen gives them the whole surface.

import "./compat.mjs";
import * as pdfjs from "./pdf.min.mjs";

// The worker fills the same helpers in before it runs pdf.js, so an older runtime parses a
// document instead of failing on a method its JavaScript does not have yet.
pdfjs.GlobalWorkerOptions.workerSrc = "./worker-boot.mjs";

const params = new URLSearchParams(location.search);
const docUrl = params.get("doc") ?? "";
let spread = params.get("spread") !== "0";

// Right to left unless the surface says otherwise: the earlier page of an opening on the right,
// the way an Arabic book reads. The toolbar's direction button is remembered in this browser
// profile, so a reader who wants left to right keeps it across documents and restarts.
const DIR_KEY = "arke.pdf.direction";
function storedDirection() {
  try {
    return localStorage.getItem(DIR_KEY);
  } catch {
    return null;
  }
}
function storeDirection(value) {
  try {
    localStorage.setItem(DIR_KEY, value);
  } catch {
    // A profile that refuses storage keeps the choice for this document only.
  }
}
let direction = storedDirection() ?? (params.get("dir") === "ltr" ? "ltr" : "rtl");

const byId = (id) => document.getElementById(id);
const rowsEl = byId("rows");
const view = byId("view");
const thumbs = byId("thumbs");
const pageBox = byId("page");
const countBox = byId("count");
const zoomBox = byId("zoom");
const findBox = byId("find");
const hitsBox = byId("hits");

let doc = null;
let count = 0;
let rotation = 0;
let zoomMode = "page";
let rows = [];
const entries = new Map();
let watcher = null;
let thumbWatcher = null;
let currentPage = 1;
let query = "";
let hits = [];
// The box one page takes at the current zoom, from page 1: a row has its real height from the
// first frame, so a turn lands on the page it means to instead of on a gap.
let boxSize = null;
let hitAt = -1;
let relayoutTimer = 0;
let fullScreen = false;

// pdf.js builds its exceptions on a prototype made with `new Error`, so their `stack` is the one
// that prototype was made with, not where the failure was: the message and the code are what says
// what went wrong.
function describe(error) {
  if (!error) return String(error);
  if (typeof error === "string") return error;
  const name = error.name || (error.constructor && error.constructor.name) || "Error";
  const lines = [`${name}: ${error.message || "(no message)"}`];
  for (const key of ["code", "details", "status", "statusText"]) {
    const value = error[key];
    if (value !== undefined && value !== null && value !== "") lines.push(`${key}: ${value}`);
  }
  return lines.join("\n");
}

function showError(error) {
  const box = byId("error");
  box.hidden = false;
  box.textContent = describe(error);
}

window.addEventListener("error", (event) => showError(event.error ?? event.message));
// A file the page could not load says which one, rather than leaving the pane empty.
window.addEventListener(
  "error",
  (event) => {
    if (event.target && event.target !== window) {
      showError(`could not load ${event.target.src || event.target.href || "a file"}`);
    }
  },
  true,
);
window.addEventListener("unhandledrejection", (event) => showError(event.reason));

function makePage(num) {
  const el = document.createElement("div");
  el.className = "page";
  el.dataset.page = String(num);
  const canvas = document.createElement("canvas");
  const textDiv = document.createElement("div");
  textDiv.className = "textLayer";
  const spinner = document.createElement("div");
  spinner.className = "spinner";
  spinner.textContent = String(num);
  el.append(canvas, textDiv, spinner);
  const entry = { num, el, canvas, textDiv, spinner, rendered: false, busy: false, scale: 1 };
  entries.set(num, entry);
  return entry;
}

function layout() {
  const keep = currentPage;
  if (watcher) watcher.disconnect();
  if (thumbWatcher) thumbWatcher.disconnect();
  rowsEl.textContent = "";
  rows = [];
  entries.clear();
  const perRow = spread ? 2 : 1;
  for (let first = 1; first <= count; first += perRow) {
    const rowEl = document.createElement("div");
    rowEl.className = spread ? (direction === "rtl" ? "row rtl" : "row ltr") : "row";
    const pages = [];
    for (let i = 0; i < perRow; i += 1) {
      const num = first + i;
      if (num > count) {
        pages.push(null);
        continue;
      }
      const entry = makePage(num);
      rowEl.appendChild(entry.el);
      pages.push(entry);
    }
    rowsEl.appendChild(rowEl);
    rows.push({ el: rowEl, pages });
  }
  byId("spread").classList.toggle("on", spread);
  byId("dir").textContent = direction === "rtl" ? "RTL" : "LTR";
  byId("fill").classList.toggle("on", fullScreen);
  for (const row of rows) for (const entry of row.pages) if (entry) applyBox(entry);
  watch();
  scrollToPage(keep, false);
  updateBox();
}

function watch() {
  watcher = new IntersectionObserver(
    (items) => {
      for (const item of items) {
        if (!item.isIntersecting) continue;
        const row = rows.find((candidate) => candidate.el === item.target);
        if (!row) continue;
        for (const entry of row.pages) if (entry) renderPage(entry);
      }
    },
    { root: view, rootMargin: "800px 0px" },
  );
  for (const row of rows) watcher.observe(row.el);
}

function targetBox() {
  // The pages of an opening meet at the gutter, so the pane's width is shared out between them
  // with nothing left between: each page gets its half of the surface exactly.
  const columns = spread ? 2 : 1;
  const width = Math.max(80, view.clientWidth / columns);
  const height = Math.max(80, view.clientHeight);
  return { width, height };
}

function scaleFor(base) {
  const box = targetBox();
  if (zoomMode === "page") return Math.min(box.width / base.width, box.height / base.height);
  if (zoomMode === "width") return box.width / base.width;
  return Number(zoomMode) || 1;
}

/// Sizes a page that has not painted yet to the last known page box: its white sheet is there
/// from the first frame, so the column is never short and nothing shows through where it belongs.
function applyBox(entry) {
  if (!boxSize || entry.rendered) return;
  entry.el.style.width = `${boxSize.width}px`;
  entry.el.style.height = `${boxSize.height}px`;
  entry.textDiv.style.width = `${boxSize.width}px`;
  entry.textDiv.style.height = `${boxSize.height}px`;
  entry.canvas.style.width = `${boxSize.width}px`;
  entry.canvas.style.height = `${boxSize.height}px`;
}

/// Reads the box one page takes at the current zoom and hands it to every page that has not
/// painted, then puts the reader back on the spread they were on: the rows above may have grown.
async function updateBox() {
  if (!doc) return;
  try {
    const page = await doc.getPage(1);
    const base = page.getViewport({ scale: 1, rotation });
    const viewport = page.getViewport({ scale: scaleFor(base), rotation });
    const width = Math.round(viewport.width);
    const height = Math.round(viewport.height);
    if (boxSize && boxSize.width === width && boxSize.height === height) return;
    boxSize = { width, height };
    for (const row of rows) for (const entry of row.pages) if (entry) applyBox(entry);
    scrollToPage(currentPage, false);
  } catch (error) {
    console.warn("page box:", error);
  }
}

async function renderPage(entry) {
  if (entry.rendered || entry.busy) return;
  entry.busy = true;
  try {
    const page = await doc.getPage(entry.num);
    const base = page.getViewport({ scale: 1, rotation });
    const scale = scaleFor(base);
    const viewport = page.getViewport({ scale, rotation });
    const ratio = window.devicePixelRatio || 1;
    entry.scale = scale;
    entry.canvas.width = Math.floor(viewport.width * ratio);
    entry.canvas.height = Math.floor(viewport.height * ratio);
    entry.canvas.style.width = `${Math.round(viewport.width)}px`;
    entry.canvas.style.height = `${Math.round(viewport.height)}px`;
    entry.el.style.width = `${Math.round(viewport.width)}px`;
    entry.el.style.height = `${Math.round(viewport.height)}px`;
    entry.textDiv.style.width = `${Math.round(viewport.width)}px`;
    entry.textDiv.style.height = `${Math.round(viewport.height)}px`;
    entry.textDiv.style.setProperty("--scale-factor", String(scale));
    entry.textDiv.style.setProperty("--total-scale-factor", String(scale));
    const context = entry.canvas.getContext("2d");
    context.setTransform(ratio, 0, 0, ratio, 0, 0);
    await page.render({ canvasContext: context, viewport }).promise;
    try {
      const text = await page.getTextContent();
      const layer = new pdfjs.TextLayer({
        textContentSource: text,
        container: entry.textDiv,
        viewport,
      });
      await layer.render();
    } catch (error) {
      // Selection is a convenience; a page without its text layer is still a page.
      console.warn("text layer:", error);
    }
    entry.rendered = true;
    entry.spinner.remove();
    markHits(entry);
  } catch (error) {
    showError(error);
  } finally {
    entry.busy = false;
  }
}

function rowOf(page) {
  return rows.find((row) => row.pages.some((entry) => entry && entry.num === page));
}

/// What the toolbar says about where the reader is: one page, or the two of the opening on screen,
/// and how many the document has.
function showPosition(page) {
  const row = rowOf(Math.min(Math.max(1, page), count));
  const shown = row ? row.pages.filter(Boolean).map((entry) => entry.num) : [page];
  const first = shown.length ? shown[0] : page;
  const last = shown.length ? shown[shown.length - 1] : page;
  pageBox.value = String(first);
  const range = shown.length > 1 ? `${first}\u2013${last}` : String(first);
  countBox.textContent = `/ ${count}`;
  countBox.title = `${range} / ${count}`;
  byId("pages").textContent = range;
}

function scrollToPage(page, smooth = true) {
  const row = rowOf(Math.min(Math.max(1, page), count));
  if (!row) return;
  currentPage = page;
  showPosition(page);
  view.scrollTo({ top: row.el.offsetTop, behavior: smooth ? "smooth" : "auto" });
  highlightThumb(page);
}

function pageInView() {
  const middle = view.scrollTop + view.clientHeight / 2;
  let best = currentPage;
  let distance = Infinity;
  for (const row of rows) {
    const start = row.el.offsetTop;
    const end = start + row.el.offsetHeight;
    const gap = middle < start ? start - middle : middle > end ? middle - end : 0;
    if (gap < distance) {
      distance = gap;
      const first = row.pages.find(Boolean);
      if (first) best = first.num;
    }
  }
  return best;
}

// Arke's pane turns a spread with Right and Left and goes to the ends with Home and End, and the
// browser's window is what has the keys now, so the same keys turn the same spread here.
function turn(delta) {
  const at = rows.indexOf(rowOf(Math.min(Math.max(1, currentPage), count)));
  if (at < 0) return;
  const row = rows[Math.min(Math.max(0, at + delta), rows.length - 1)];
  const first = row && row.pages.find(Boolean);
  if (first) scrollToPage(first.num);
}

function turnTo(end) {
  const row = rows[end ? rows.length - 1 : 0];
  const first = row && row.pages.find(Boolean);
  if (first) scrollToPage(first.num);
}

function onScroll() {
  const page = pageInView();
  if (page !== currentPage) {
    currentPage = page;
    showPosition(page);
    highlightThumb(page);
  }
}

function relayout() {
  window.clearTimeout(relayoutTimer);
  relayoutTimer = window.setTimeout(() => layout(), 120);
}

function setZoom(mode) {
  zoomMode = mode;
  zoomBox.value = mode;
  layout();
}

function stepZoom(direction) {
  const steps = ["0.5", "0.75", "1", "1.25", "1.5", "2", "3", "4"];
  const now = typeof zoomMode === "number" ? zoomMode : zoomMode === "page" ? 1 : 1.25;
  const next =
    direction > 0
      ? steps.find((step) => Number(step) > now + 0.001) ?? steps[steps.length - 1]
      : [...steps].reverse().find((step) => Number(step) < now - 0.001) ?? steps[0];
  setZoom(Number(next));
}

function toggleSpread() {
  spread = !spread;
  layout();
}

/// Right to left, or left to right: which half of the opening the earlier page sits on.
function toggleDirection() {
  direction = direction === "rtl" ? "ltr" : "rtl";
  storeDirection(direction);
  layout();
}

/// Full screen: the pages take the whole surface and the toolbar shows itself when the pointer
/// comes to the top edge. Esc, the button, or F leaves it.
function setFullScreen(on) {
  fullScreen = on;
  document.body.classList.toggle("fill", on);
  byId("fill").classList.toggle("on", on);
  byId("fill").title = on ? "Leave full screen" : "Full screen";
  // Full screen is the window's, not the pane's surface: the host grows the surface over the whole
  // window, so the pages grow with it, and puts it back when the reader leaves.
  try {
    window.chrome?.webview?.postMessage(on ? "fill" : "unfill");
  } catch (error) {
    console.warn("fill:", error);
  }
  relayout();
}

function toggleFullScreen() {
  setFullScreen(!fullScreen);
}

function rotate() {
  rotation = (rotation + 90) % 360;
  layout();
}

async function runSearch(text) {
  query = text.trim();
  hits = [];
  hitAt = -1;
  if (query) {
    const needle = query.toLowerCase();
    for (let num = 1; num <= count; num += 1) {
      const page = await doc.getPage(num);
      const content = await page.getTextContent();
      const line = content.items.map((item) => item.str).join(" ");
      let at = line.toLowerCase().indexOf(needle);
      while (at >= 0) {
        hits.push({ page: num });
        at = line.toLowerCase().indexOf(needle, at + needle.length);
      }
    }
  }
  hitAt = hits.length ? 0 : -1;
  refreshHits();
  if (hitAt >= 0) goToHit();
}

function refreshHits() {
  hitsBox.textContent = query ? `${hitAt < 0 ? 0 : hitAt + 1}/${hits.length}` : "";
  for (const entry of entries.values()) markHits(entry);
}

function markHits(entry) {
  if (!entry.rendered) return;
  const needle = query.toLowerCase();
  const spans = entry.textDiv.querySelectorAll("span");
  for (const span of spans) {
    const on = needle && span.textContent.toLowerCase().includes(needle);
    span.classList.toggle("hit", Boolean(on));
  }
}

function goToHit() {
  if (hitAt < 0 || !hits.length) return;
  const hit = hits[hitAt];
  scrollToPage(hit.page);
  const entry = entries.get(hit.page);
  if (entry) {
    entry.el.classList.add("flash");
    window.setTimeout(() => entry.el.classList.remove("flash"), 900);
  }
}

function nextHit(step) {
  if (!hits.length) return;
  hitAt = (hitAt + step + hits.length) % hits.length;
  refreshHits();
  goToHit();
}

function highlightThumb(page) {
  for (const thumb of thumbs.querySelectorAll(".thumb")) {
    thumb.classList.toggle("on", Number(thumb.dataset.page) === page);
  }
}

function buildThumbs() {
  thumbs.textContent = "";
  if (thumbWatcher) thumbWatcher.disconnect();
  thumbWatcher = new IntersectionObserver(
    (items) => {
      for (const item of items) {
        if (!item.isIntersecting) continue;
        thumbWatcher.unobserve(item.target);
        drawThumb(item.target);
      }
    },
    { root: thumbs, rootMargin: "400px 0px" },
  );
  for (let num = 1; num <= count; num += 1) {
    const button = document.createElement("button");
    button.className = "thumb";
    button.dataset.page = String(num);
    const canvas = document.createElement("canvas");
    const label = document.createElement("span");
    label.textContent = String(num);
    button.append(canvas, label);
    button.addEventListener("click", () => scrollToPage(num));
    thumbs.appendChild(button);
    thumbWatcher.observe(button);
  }
}

async function drawThumb(button) {
  try {
    const num = Number(button.dataset.page);
    const page = await doc.getPage(num);
    const base = page.getViewport({ scale: 1, rotation });
    const viewport = page.getViewport({ scale: 118 / base.width, rotation });
    const canvas = button.querySelector("canvas");
    const ratio = window.devicePixelRatio || 1;
    canvas.width = Math.floor(viewport.width * ratio);
    canvas.height = Math.floor(viewport.height * ratio);
    canvas.style.height = `${Math.round(viewport.height)}px`;
    const context = canvas.getContext("2d");
    context.setTransform(ratio, 0, 0, ratio, 0, 0);
    await page.render({ canvasContext: context, viewport }).promise;
  } catch (error) {
    showError(error);
  }
}

function toggleThumbs() {
  const open = thumbs.hidden;
  thumbs.hidden = !open;
  byId("sidebar").classList.toggle("on", open);
  if (open) buildThumbs();
  relayout();
}

function wire() {
  byId("sidebar").addEventListener("click", toggleThumbs);
  byId("zoom-out").addEventListener("click", () => stepZoom(-1));
  byId("zoom-in").addEventListener("click", () => stepZoom(1));
  byId("spread").addEventListener("click", toggleSpread);
  byId("dir").addEventListener("click", toggleDirection);
  byId("fill").addEventListener("click", toggleFullScreen);
  byId("rotate").addEventListener("click", rotate);
  byId("prev").addEventListener("click", () => turn(-1));
  byId("next").addEventListener("click", () => turn(1));
  byId("find-prev").addEventListener("click", () => nextHit(-1));
  byId("find-next").addEventListener("click", () => nextHit(1));
  zoomBox.addEventListener("change", () => setZoom(zoomBox.value));
  pageBox.addEventListener("change", () => scrollToPage(Number(pageBox.value) || 1));
  pageBox.addEventListener("keydown", (event) => {
    if (event.key === "Enter") scrollToPage(Number(pageBox.value) || 1);
  });
  let timer = 0;
  findBox.addEventListener("input", () => {
    window.clearTimeout(timer);
    timer = window.setTimeout(() => runSearch(findBox.value), 350);
  });
  findBox.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      if (event.shiftKey) nextHit(-1);
      else if (hits.length) nextHit(1);
      else runSearch(findBox.value);
    }
  });
  view.addEventListener("scroll", onScroll, { passive: true });
  new ResizeObserver(relayout).observe(view);
  window.addEventListener("keydown", (event) => {
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "f") {
      event.preventDefault();
      findBox.focus();
      findBox.select();
      return;
    }
    if (event.key === "Escape" && fullScreen) {
      event.preventDefault();
      setFullScreen(false);
      return;
    }
    if (event.key.toLowerCase() === "f" && !event.ctrlKey && !event.metaKey) {
      if (event.target === pageBox || event.target === findBox) return;
      event.preventDefault();
      toggleFullScreen();
      return;
    }
    if (event.target === pageBox || event.target === findBox) return;
    const keys = {
      ArrowRight: () => turn(1),
      PageDown: () => turn(1),
      ArrowLeft: () => turn(-1),
      PageUp: () => turn(-1),
      Home: () => turnTo(false),
      End: () => turnTo(true),
    };
    const action = keys[event.key];
    if (action) {
      event.preventDefault();
      action();
    }
  });
}

async function main() {
  wire();
  if (!docUrl) {
    showError("No document was given.");
    return;
  }
  doc = await pdfjs.getDocument({
    url: docUrl,
    cMapUrl: "./cmaps/",
    cMapPacked: true,
    standardFontDataUrl: "./standard_fonts/",
    wasmUrl: "./wasm/",
  }).promise;
  count = doc.numPages;
  countBox.textContent = `/ ${count}`;
  layout();
  // The pane's size is not settled while the first page is being drawn: lay it out once more when
  // it is, so a spread is fitted to the pane it ends up in.
  window.setTimeout(relayout, 300);
}

// A failure to read the document at all is said plainly: the address, what came back, and the
// pdf.js build, which is more than pdf.js's own error carries.
main().catch(async (error) => {
  let probe = "";
  try {
    const response = await fetch(docUrl);
    const type = response.headers.get("content-type");
    probe = `\n${docUrl} answered ${response.status} ${response.statusText}, ${type}`;
  } catch (failure) {
    probe = `\n${docUrl} could not be fetched: ${describe(failure)}`;
  }
  showError(`${describe(error)}${probe}\npdf.js ${pdfjs.version}`);
});
