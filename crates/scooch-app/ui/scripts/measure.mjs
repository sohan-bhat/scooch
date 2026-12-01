import { execFile, execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { join, resolve } from 'node:path';
import { promisify } from 'node:util';
import { webkit } from 'playwright-core';

const run = promisify(execFile);
const root = resolve(import.meta.dirname, '..');
const site = resolve(process.env.MEASURE_DIST ?? join(root, 'dist-mock'));
const out = resolve(process.env.MEASURE_OUT ?? join(root, 'shots'));
const sized = join(out, 'sized');
const port = Number(process.env.MEASURE_PORT ?? 5183);
const runs = Number(process.env.MEASURE_RUNS ?? 5);
const idleSeconds = Number(process.env.MEASURE_IDLE ?? 30);
const label = process.env.MEASURE_LABEL ?? 'now';
const quick = Boolean(process.env.MEASURE_QUICK);
mkdirSync(sized, { recursive: true });

const types = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.woff2': 'font/woff2', '.jpg': 'image/jpeg', '.json': 'application/json', '.svg': 'image/svg+xml', '.png': 'image/png' };

function dimensions(file) {
  const text = execFileSync('sips', ['-g', 'pixelWidth', '-g', 'pixelHeight', file], { encoding: 'utf8' });
  return [Number(/pixelWidth: (\d+)/.exec(text)[1]), Number(/pixelHeight: (\d+)/.exec(text)[1])];
}

function fitted(file, width, height) {
  const target = join(sized, `${file.replace(/[\\/]/g, '_')}-${width}x${height}.jpg`);
  if (existsSync(target)) return target;
  const [sw, sh] = dimensions(file);
  const scale = Math.min(1, Math.max(width / sw, height / sh));
  const cropW = Math.min(width, Math.round(sw * scale));
  const cropH = Math.min(height, Math.round(sh * scale));
  const rw = Math.max(cropW, Math.round(sw * scale));
  const rh = Math.max(cropH, Math.round(sh * scale));
  const middle = `${target}.mid.jpg`;
  execFileSync('sips', ['-z', String(rh), String(rw), file, '--out', middle], { stdio: 'ignore' });
  execFileSync('sips', ['--cropToHeightWidth', String(cropH), String(cropW), '-s', 'formatOptions', '84', middle, '--out', target], { stdio: 'ignore' });
  return target;
}

function serve() {
  const server = createServer((request, response) => {
    const url = new URL(request.url, `http://localhost:${port}`);
    let file = join(site, decodeURIComponent(url.pathname === '/' ? '/index.html' : url.pathname));
    if (!file.startsWith(site) || !existsSync(file) || !statSync(file).isFile()) {
      response.writeHead(404).end();
      return;
    }
    const width = Number(url.searchParams.get('w'));
    const height = Number(url.searchParams.get('h'));
    if (file.endsWith('.jpg') && width > 0 && height > 0) file = fitted(file, width, height);
    const kind = types[file.slice(file.lastIndexOf('.'))] ?? 'application/octet-stream';
    const body = readFileSync(file);
    response.writeHead(200, { 'content-type': kind, 'content-length': body.length, 'cache-control': 'no-cache', connection: 'close' }).end(body);
  });
  return new Promise((done) => server.listen(port, '127.0.0.1', () => done(server)));
}

const probe = () => {
  const real = { timeout: window.setTimeout.bind(window), frame: window.requestAnimationFrame.bind(window) };
  const m = { counts: { timeout: 0, interval: 0, frame: 0, idle: 0 }, lag: [], events: {} };
  window.__m = m;
  window.__real = real;
  const wrap = (name, key) => {
    const original = window[name];
    if (!original) return;
    window[name] = function (...args) {
      m.counts[key] += 1;
      return original.apply(window, args);
    };
  };
  wrap('setTimeout', 'timeout');
  wrap('setInterval', 'interval');
  wrap('requestAnimationFrame', 'frame');
  wrap('requestIdleCallback', 'idle');
  const painted = (name) => real.frame(() => real.timeout(() => (m.events[name] = performance.now()), 0));
  window.__painted = painted;
  if (new URLSearchParams(location.search).has('lag')) {
    let last = performance.now();
    m.lagging = true;
    const tick = (now) => {
      if (now - last > 50) m.lag.push({ at: Math.round(last), ms: Math.round(now - last) });
      last = now;
      if (m.lagging) real.frame(tick);
    };
    real.frame(tick);
  }
  const press = new URLSearchParams(location.search).has('press');
  const seen = new MutationObserver(() => {
    const control = document.querySelector('[role="switch"]');
    if (control && !m.events.switchShown) {
      m.events.switchShown = performance.now();
      painted('switchShownPainted');
      if (press) {
        const before = control.getAttribute('aria-checked');
        const watch = new MutationObserver(() => {
          if (control.getAttribute('aria-checked') !== before && !m.events.switchAnswered) {
            m.events.switchAnswered = performance.now();
            painted('switchAnsweredPainted');
            watch.disconnect();
          }
        });
        watch.observe(control, { attributes: true });
        control.click();
      }
    }
  });
  seen.observe(document, { childList: true, subtree: true });
};

async function open(context, url, page = null) {
  for (let attempt = 0; attempt < 6; attempt += 1) {
    const tab = page ?? (await context.newPage());
    try {
      await tab.goto(url, { waitUntil: 'load', timeout: 20000 });
      return tab;
    } catch (error) {
      if (attempt === 5) throw error;
      if (!page) await tab.close();
    }
  }
}

async function ready(page) {
  await page.waitForSelector('main');
  await page.evaluate(() => document.fonts.ready);
  await page.waitForFunction(() =>
    [...document.images]
      .filter((image) => {
        const box = image.getBoundingClientRect();
        return box.width > 0 && box.right > 0 && box.left < innerWidth && box.bottom > 0 && box.top < innerHeight;
      })
      .every((image) => image.complete && image.naturalWidth > 0)
  );
}

function median(values) {
  const sorted = values.filter((value) => typeof value === 'number').sort((a, b) => a - b);
  return sorted.length ? Math.round(sorted[Math.floor(sorted.length / 2)] * 10) / 10 : null;
}

async function cpu(pattern) {
  const { stdout } = await run('ps', ['-axo', 'pid=,time=,comm=']);
  let total = 0;
  const parts = {};
  for (const line of stdout.split('\n')) {
    if (!line.includes(pattern)) continue;
    const [, time, ...rest] = line.trim().split(/\s+/);
    const [minutes, seconds] = time.split(':');
    const used = Number(minutes) * 60 + Number(seconds);
    const name = rest.join(' ').split('/').pop();
    parts[name] = (parts[name] ?? 0) + used;
    total += used;
  }
  return { total, parts };
}

const base = `http://127.0.0.1:${port}/`;
const report = { label, runs, opens: [], presses: [], lag: null, pictures: null, idle: null, pick: null };
let server;
let browser;
try {
  server = await serve();
  browser = await webkit.launch({ headless: true, executablePath: process.env.WK || undefined });
  const fresh = async (viewport = { width: 900, height: 620 }) => {
    const context = await browser.newContext({ viewport, deviceScaleFactor: 2, colorScheme: 'dark' });
    await context.addInitScript(probe);
    return context;
  };

  for (let index = 0; index < runs + 1; index += 1) {
    const context = await fresh();
    try {
      const page = await open(context, `${base}?state=mac-on`);
      await ready(page);
      await page.waitForFunction(() => window.__m.events.switchShownPainted);
      const timing = await page.evaluate(() => {
        const paint = Object.fromEntries(performance.getEntriesByType('paint').map((entry) => [entry.name, entry.startTime]));
        const nav = performance.getEntriesByType('navigation')[0];
        return { paint, domContentLoaded: nav?.domContentLoadedEventEnd, load: nav?.loadEventEnd, ...window.__m.events };
      });
      if (index > 0) report.opens.push(timing);
    } finally {
      await context.close();
    }
  }

  for (let index = 0; index < runs; index += 1) {
    const context = await fresh();
    try {
      const page = await open(context, `${base}?state=mac-on&press`);
      await page.waitForFunction(() => window.__m.events.switchAnsweredPainted, null, { timeout: 10000 });
      report.presses.push(await page.evaluate(() => window.__m.events));
    } finally {
      await context.close();
    }
  }

  for (let round = 0; round < 2; round += 1) {
    const context = await fresh();
    try {
      const page = await open(context, `${base}?state=mac-on&lag`);
      await ready(page);
      await page.evaluate(() => new Promise((done) => window.__real.timeout(done, 1500)));
      const loadLag = await page.evaluate(() => window.__m.lag.splice(0));
      const control = page.locator('[role="switch"]').nth(1);
      const presses = [];
      for (let step = 0; step < 6; step += 1) {
        await page.evaluate(() => {
          const control = document.querySelectorAll('[role="switch"]')[1];
          const before = control.getAttribute('aria-checked');
          window.__m.events.pressed = null;
          window.__m.events.pressedPainted = null;
          const watch = new MutationObserver(() => {
            if (control.getAttribute('aria-checked') !== before) {
              window.__m.events.pressed = performance.now();
              window.__painted('pressedPainted');
              watch.disconnect();
            }
          });
          watch.observe(control, { attributes: true });
          control.addEventListener('click', (event) => (window.__m.events.clicked = event.timeStamp), { once: true, capture: true });
        });
        await control.click();
        await page.waitForFunction(() => window.__m.events.pressedPainted);
        const events = await page.evaluate(() => window.__m.events);
        presses.push({ toState: events.pressed - events.clicked, toPaint: events.pressedPainted - events.clicked });
        await page.evaluate(() => new Promise((done) => window.__real.timeout(done, 300)));
      }
      const pick = await page.evaluate(async () => {
        const items = [...document.querySelectorAll('[data-slot="toggle-group-item"]')];
        const target = items.find((item) => item.getAttribute('data-state') !== 'on' && item.getAttribute('aria-label')?.includes('fox')) ?? items[3];
        const screen = document.querySelector('[data-screen]');
        const before = [...screen.querySelectorAll('img')].map((image) => image.src).join(' ');
        const result = {};
        const started = performance.now();
        await new Promise((done) => {
          const watch = new MutationObserver(() => {
            if (target.getAttribute('data-state') === 'on' && !result.ring) {
              result.ring = performance.now() - started;
              window.__real.frame(() => window.__real.timeout(() => (result.ringPainted = performance.now() - started), 0));
            }
            const now = [...screen.querySelectorAll('img')];
            const fresh = now.find((image) => !before.includes(image.src));
            if (fresh && !result.preview) {
              result.preview = performance.now() - started;
              const shown = () => window.__real.frame(() => window.__real.timeout(() => {
                result.previewPainted = performance.now() - started;
                done();
              }, 0));
              if (fresh.complete && fresh.naturalWidth > 0) shown();
              else fresh.addEventListener('load', shown, { once: true });
            }
          });
          watch.observe(document.body, { attributes: true, childList: true, subtree: true });
          target.click();
          window.__real.timeout(done, 5000);
        });
        return result;
      });
      await page.evaluate(() => new Promise((done) => window.__real.timeout(done, 1000)));
      const actionLag = await page.evaluate(() => window.__m.lag.splice(0));
      report.lag = { load: loadLag, actions: actionLag };
      report.press = { toState: median(presses.map((press) => press.toState)), toPaint: median(presses.map((press) => press.toPaint)), all: presses.map((press) => Math.round(press.toPaint * 10) / 10) };
      report.pick = pick;
    } finally {
      await context.close();
    }
  }

  const pictures = {};
  for (const [width, height] of quick ? [] : [
    [900, 620],
    [640, 480],
  ]) {
    const context = await fresh({ width, height });
    try {
      const page = await open(context, `${base}?state=mac-on`);
      await ready(page);
      await page.evaluate(() => new Promise((done) => window.__real.timeout(done, 800)));
      await ready(page);
      pictures[`${width}x${height}`] = await page.evaluate(() =>
        [...document.images]
          .filter((image) => image.complete && image.naturalWidth > 0)
          .map((image) => {
            const box = image.getBoundingClientRect();
            const drawnW = Math.round(box.width * devicePixelRatio);
            const drawnH = Math.round(box.height * devicePixelRatio);
            return { src: image.src.split('/').slice(-2).join('/'), decoded: `${image.naturalWidth}x${image.naturalHeight}`, drawn: `${drawnW}x${drawnH}`, ratio: Math.round(((image.naturalWidth * image.naturalHeight) / Math.max(1, drawnW * drawnH)) * 100) / 100 };
          })
      );
      await page.screenshot({ path: join(out, `${label}-mac-on-${width}x${height}.png`) });
      for (const state of ['mac-off', 'mac-automation', 'mac-two']) {
        await open(context, `${base}?state=${state}`, page);
        await ready(page);
        await page.evaluate(() => new Promise((done) => window.__real.timeout(done, 800)));
        await page.screenshot({ path: join(out, `${label}-${state}-${width}x${height}.png`) });
      }
    } finally {
      await context.close();
    }
  }
  report.pictures = pictures;

  if (!quick) {
    const context = await fresh();
    try {
      const page = await open(context, `${base}?state=mac-on`);
      await ready(page);
      await page.evaluate(() => new Promise((done) => window.__real.timeout(done, 2000)));
      await page.evaluate(() => {
        window.__m.counts = { timeout: 0, interval: 0, frame: 0, idle: 0 };
      });
      const pattern = 'ms-playwright/webkit';
      const before = await cpu(pattern);
      await new Promise((done) => setTimeout(done, idleSeconds * 1000));
      const after = await cpu(pattern);
      const inside = await page.evaluate(() => ({ counts: window.__m.counts, animations: document.getAnimations().filter((animation) => animation.playState === 'running').length }));
      const parts = Object.fromEntries(Object.keys(after.parts).map((name) => [name, Math.round((after.parts[name] - (before.parts[name] ?? 0)) * 1000)]));
      report.idle = { seconds: idleSeconds, cpuMs: Math.round((after.total - before.total) * 1000), parts, ...inside };
    } finally {
      await context.close();
    }
  }
} finally {
  await browser?.close();
  await new Promise((done) => (server ? server.close(done) : done()));
}

report.summary = {
  firstContentfulPaint: median(report.opens.map((open) => open.paint['first-contentful-paint'])),
  firstPaint: median(report.opens.map((open) => open.paint['first-paint'])),
  domContentLoaded: median(report.opens.map((open) => open.domContentLoaded)),
  load: median(report.opens.map((open) => open.load)),
  switchShownPainted: median(report.opens.map((open) => open.switchShownPainted)),
  switchAnsweredPainted: median(report.presses.map((press) => press.switchAnsweredPainted)),
  longFramesAtLoad: report.lag?.load,
  longFramesInActions: report.lag?.actions,
  pressToPaint: report.press,
  pick: report.pick,
  idle: report.idle,
};
writeFileSync(join(out, `${label}-measure.json`), `${JSON.stringify(report, null, 2)}\n`);
console.log(JSON.stringify(report.summary, null, 2));
console.log(JSON.stringify(report.pictures, null, 2));
