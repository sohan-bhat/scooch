import { existsSync, mkdirSync, readFileSync, statSync } from 'node:fs';
import { createServer } from 'node:http';
import { join, resolve } from 'node:path';
import { webkit } from 'playwright-core';

const root = resolve(import.meta.dirname, '..');
const site = resolve(process.env.SHOTS_DIST ?? join(root, 'dist-mock'));
const out = resolve(process.env.SHOTS_DIR ?? join(root, 'shots'));
const port = Number(process.env.SHOTS_PORT ?? 5184);
const scheme = process.env.SHOTS_SCHEME ?? 'dark';
const sizes = (process.env.SHOTS_SIZES ?? '480x470,420x420').split(',').map((size) => size.split('x').map(Number));
const only = process.argv.slice(2);
mkdirSync(out, { recursive: true });

const types = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.woff2': 'font/woff2', '.jpg': 'image/jpeg', '.json': 'application/json', '.svg': 'image/svg+xml', '.png': 'image/png' };

const states = [
  ['mac-on'],
  ['mac-two'],
  ['mac-off'],
  ['mac-pending'],
  ['mac-starting'],
  ['mac-flip'],
  ['mac-reduced', { reducedMotion: 'reduce' }],
  ['mac-large-text'],
  ['mac-focus-toggle', { state: 'mac-on', tabs: 1 }],
  ['mac-focus-plus', { state: 'mac-on', tabs: 2 }],
  ['mac-focus-picture', { state: 'mac-on', tabs: 3 }],
  ['mac-focus-switch', { state: 'mac-on', tabs: 4 }],
  ['mac-drop', { state: 'mac-on', query: '&drop' }],
  ['mac-loading', { state: 'mac-on', held: /thumbs\// }],
  ['mac-missing', { state: 'mac-on', lost: /thumbs\/(golden-tree|great-wave|two-swans)/ }],
  ['mac-automation'],
  ['mac-asking'],
  ['mac-finder'],
  ['mac-move'],
  ['mac-slideshow'],
  ['mac-moving'],
  ['mac-moving-off'],
  ['mac-stopped'],
  ['mac-other'],
  ['mac-use-failed'],
  ['mac-off-failed'],
  ['mac-move-failed'],
  ['win-on'],
  ['win-off'],
  ['win-video'],
  ['win-admin'],
  ['win-startup'],
  ['win-text-150'],
  ['win-text-200'],
  ['win-text-200-problem'],
  ['gnome-two'],
  ['gnome-icons'],
  ['gnome-missing'],
  ['gnome-color'],
  ['linux-unknown'],
  ['xfce-on'],
  ['xfce-off'],
  ['xfce-text-200'],
  ['no-screen'],
].filter(([name]) => only.length === 0 || only.includes(name));

function serve() {
  const server = createServer((request, response) => {
    const url = new URL(request.url, `http://127.0.0.1:${port}`);
    const file = join(site, decodeURIComponent(url.pathname === '/' ? '/index.html' : url.pathname));
    if (!file.startsWith(site) || !existsSync(file) || !statSync(file).isFile()) {
      response.writeHead(404).end();
      return;
    }
    const body = readFileSync(file);
    response.writeHead(200, { 'content-type': types[file.slice(file.lastIndexOf('.'))] ?? 'application/octet-stream', 'content-length': body.length, 'cache-control': 'no-cache', connection: 'close' }).end(body);
  });
  return new Promise((done) => server.listen(port, '127.0.0.1', () => done(server)));
}

const settled = () =>
  [...document.images]
    .filter((image) => {
      const box = image.getBoundingClientRect();
      return box.width === 0 || (box.right > 0 && box.left < innerWidth && box.bottom > 0 && box.top < innerHeight);
    })
    .every((image) => image.complete);

let server;
let browser;
try {
  server = await serve();
  browser = await webkit.launch({ headless: true, executablePath: process.env.WK || undefined });
  for (const [width, height] of sizes) {
    for (const [name, options = {}] of states) {
      const context = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: 2, colorScheme: scheme, reducedMotion: options.reducedMotion ?? 'no-preference' });
      try {
        const page = await context.newPage();
        page.on('pageerror', (error) => console.error(name, error.message));
        if (options.held) await page.route(options.held, () => undefined);
        if (options.lost) await page.route(options.lost, (route) => route.abort());
        await page.goto(`http://127.0.0.1:${port}/?state=${options.state ?? name}${options.query ?? ''}`, { waitUntil: 'domcontentloaded' });
        await page.waitForSelector('main');
        await page.evaluate(() => document.documentElement.setAttribute('data-still', ''));
        await page.evaluate(() => document.fonts.ready);
        if (!options.held) await page.waitForFunction(settled);
        await page.waitForTimeout(250);
        if (!options.held) await page.waitForFunction(settled);
        for (let step = 0; step < (options.tabs ?? 0); step += 1) await page.keyboard.press('Tab');
        const file = join(out, `${name}-${scheme}-${width}x${height}.png`);
        await page.screenshot({ path: file });
        console.log(file);
      } finally {
        await context.close();
      }
    }
  }
} finally {
  await browser?.close();
  await new Promise((done) => (server ? server.close(done) : done()));
}
