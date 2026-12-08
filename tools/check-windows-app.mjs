// Fetch the delivered zip the way a person would: a real browser opens the share page and
// presses its Download button. The name the browser suggests is the name a user would get.
import { chromium } from "playwright";
import fs from "node:fs";
import path from "node:path";

const url = process.env.CHECK_URL;
const dir = process.env.CHECK_DIR || "D:\\\\check";
fs.mkdirSync(dir, { recursive: true });
const log = [];
const say = (line) => { log.push(line); console.log(line); };
const codes = (s) => [...s].map((c) => "U+" + c.codePointAt(0).toString(16).toUpperCase().padStart(4, "0")).join(" ");

async function attempt(headless) {
  const browser = await chromium.launch({ headless, args: ["--no-sandbox"] });
  const context = await browser.newContext({ acceptDownloads: true, locale: "ar-EG" });
  const page = await context.newPage();
  page.on("console", (m) => { if (m.type() === "error") say("console error: " + m.text().slice(0, 200)); });
  say(`headless=${headless}: opening the share page`);
  await page.goto(url, { waitUntil: "domcontentloaded", timeout: 180000 });
  await page.waitForTimeout(8000);
  const title = await page.title();
  say(`headless=${headless}: title "${title}"`);
  const body = (await page.innerText("body")).slice(0, 600).replace(/\s+/g, " ");
  say(`headless=${headless}: body starts "${body}"`);
  const button = page.getByRole("button", { name: /^Download$/i }).first();
  await button.waitFor({ state: "visible", timeout: 180000 });
  say(`headless=${headless}: the Download button is on the page`);
  const [download] = await Promise.all([
    page.waitForEvent("download", { timeout: 900000 }),
    button.click(),
  ]);
  const suggested = download.suggestedFilename();
  say(`headless=${headless}: the browser suggests "${suggested}"`);
  say(`headless=${headless}: its characters ${codes(suggested)}`);
  const target = path.join(dir, suggested);
  await download.saveAs(target);
  const size = fs.statSync(target).size;
  say(`headless=${headless}: saved ${target} (${size} bytes)`);
  await browser.close();
  return size > 1000000;
}

let ok = false;
for (const headless of [true, false]) {
  try { ok = await attempt(headless); } catch (error) { say(`headless=${headless}: failed: ${String(error).split("\n")[0]}`); }
  if (ok) break;
}
fs.writeFileSync(path.join(dir, "log-download.txt"), log.join("\n"), "utf8");
if (!ok) { console.error("no download"); process.exit(1); }
