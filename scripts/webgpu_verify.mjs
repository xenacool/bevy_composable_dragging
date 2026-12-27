#!/usr/bin/env node
// Automated Chrome WebGPU verification for wasm32-unknown-unknown Bevy bundles.
// Serves a wasm-bindgen output directory on an ephemeral localhost port, launches
// Chrome with WebGPU enabled, verifies BrowserWebGpu adapter initialization,
// asserts zero WGSL/shader/pipeline/runtime errors across rendered frames, and
// confirms a non-blank compositor screenshot.

import { spawn } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import zlib from 'node:zlib';

const MIME_TYPES = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'application/javascript; charset=utf-8',
  '.mjs': 'application/javascript; charset=utf-8',
  '.wasm': 'application/wasm',
  '.css': 'text/css; charset=utf-8',
  '.png': 'image/png',
  '.json': 'application/json; charset=utf-8',
};

const FATAL_PATTERNS = [
  /Invalid ShaderModule/i,
  /Invalid RenderPipeline/i,
  /Invalid ComputePipeline/i,
  /uniformity/i,
  /non-uniform/i,
  /wgpu error/i,
  /Validation Error/i,
  /Unable to find a GPU/i,
  /panicked at/i,
  /RuntimeError:/i,
  /WASM init failed/i,
];

function parseArgs(argv) {
  const args = {
    dir: null,
    timeoutSecs: 45,
    frames: 15,
    screenshot: null,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const a = argv[i];
    if (a === '--timeout' && i + 1 < argv.length) {
      args.timeoutSecs = Number(argv[++i]);
    } else if (a === '--frames' && i + 1 < argv.length) {
      args.frames = Number(argv[++i]);
    } else if (a === '--screenshot' && i + 1 < argv.length) {
      args.screenshot = argv[++i];
    } else if (!a.startsWith('-') && !args.dir) {
      args.dir = a;
    } else {
      throw new Error(`Unknown argument: ${a}`);
    }
  }
  if (!args.dir) {
    throw new Error(
      'Usage: node scripts/webgpu_verify.mjs <bundle_dir> [--timeout <secs>] [--frames <n>] [--screenshot <path>]',
    );
  }
  args.dir = path.resolve(args.dir);
  if (!args.screenshot) {
    args.screenshot = path.join(args.dir, 'verify.png');
  }
  return args;
}

function findChrome() {
  const candidates = [
    process.env.CHROME,
    '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
    '/Applications/Chromium.app/Contents/MacOS/Chromium',
    '/usr/bin/google-chrome',
    '/usr/bin/google-chrome-stable',
    '/usr/bin/chromium',
    '/usr/bin/chromium-browser',
  ].filter(Boolean);
  for (const bin of candidates) {
    if (fs.existsSync(bin)) return bin;
  }
  throw new Error('Chrome/Chromium binary not found; set CHROME=/path/to/chrome');
}

function startStaticServer(rootDir) {
  return new Promise((resolve, reject) => {
    const server = http.createServer((req, res) => {
      const reqUrl = new URL(req.url || '/', 'http://127.0.0.1');
      let rel = decodeURIComponent(reqUrl.pathname);
      if (rel === '/favicon.ico') {
        res.writeHead(204);
        res.end();
        return;
      }
      if (rel === '/') rel = '/index.html';
      const target = path.resolve(rootDir, `.${rel}`);
      if (!target.startsWith(rootDir)) {
        res.writeHead(403);
        res.end('Forbidden');
        return;
      }
      fs.readFile(target, (err, data) => {
        if (err) {
          res.writeHead(404);
          res.end('Not Found');
          return;
        }
        const ext = path.extname(target).toLowerCase();
        res.writeHead(200, {
          'Content-Type': MIME_TYPES[ext] || 'application/octet-stream',
          'Cache-Control': 'no-store',
        });
        res.end(data);
      });
    });
    server.on('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const addr = server.address();
      resolve({ server, port: addr.port });
    });
  });
}

function launchChrome(chromeBin, userDataDir) {
  const headless = process.env.WEBGPU_HEADLESS !== '0';
  const flags = [
    ...(headless ? ['--headless=new'] : []),
    '--remote-debugging-port=0',
    `--user-data-dir=${userDataDir}`,
    '--window-size=1280,720',
    '--no-first-run',
    '--no-default-browser-check',
    '--enable-unsafe-webgpu',
    '--disable-background-timer-throttling',
    '--disable-renderer-backgrounding',
    'about:blank',
  ];

  const proc = spawn(chromeBin, flags, {
    stdio: ['ignore', 'ignore', 'pipe'],
  });

  const stderrLines = [];
  let wsEndpointPromiseResolve;
  let wsEndpointPromiseReject;
  const wsEndpointPromise = new Promise((resolve, reject) => {
    wsEndpointPromiseResolve = resolve;
    wsEndpointPromiseReject = reject;
  });

  let stderrBuf = '';
  let resolved = false;
  proc.stderr.on('data', (chunk) => {
    stderrBuf += chunk.toString('utf8');
    let nl;
    while ((nl = stderrBuf.indexOf('\n')) !== -1) {
      const line = stderrBuf.slice(0, nl).trim();
      stderrBuf = stderrBuf.slice(nl + 1);
      if (line) stderrLines.push(line);
      if (!resolved) {
        const match = line.match(/DevTools listening on (ws:\/\/\S+)/);
        if (match) {
          resolved = true;
          wsEndpointPromiseResolve(match[1]);
        }
      }
    }
  });

  proc.on('exit', (code, signal) => {
    if (!resolved) {
      resolved = true;
      wsEndpointPromiseReject(
        new Error(`Chrome exited before DevTools ready (code=${code}, signal=${signal}): ${stderrLines.slice(-10).join(' | ')}`),
      );
    }
  });

  return { proc, wsEndpointPromise, stderrLines };
}

class CdpClient {
  constructor(wsUrl) {
    this.ws = new WebSocket(wsUrl);
    this.nextId = 1;
    this.pending = new Map();
    this.listeners = new Map();
    this.ready = new Promise((resolve, reject) => {
      this.ws.addEventListener('open', resolve, { once: true });
      this.ws.addEventListener('error', (e) => reject(new Error(`CDP WebSocket error: ${e.message || e}`)), { once: true });
    });
    this.ws.addEventListener('message', (event) => {
      const msg = JSON.parse(String(event.data));
      if (msg.id !== undefined) {
        const entry = this.pending.get(msg.id);
        if (entry) {
          this.pending.delete(msg.id);
          if (msg.error) {
            entry.reject(new Error(`CDP error ${msg.error.code}: ${msg.error.message}`));
          } else {
            entry.resolve(msg.result);
          }
        }
      } else if (msg.method) {
        const handlers = this.listeners.get(msg.method);
        if (handlers) {
          for (const fn of handlers) fn(msg.params);
        }
      }
    });
  }

  on(method, fn) {
    if (!this.listeners.has(method)) this.listeners.set(method, []);
    this.listeners.get(method).push(fn);
  }

  async send(method, params = {}) {
    await this.ready;
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }

  close() {
    try {
      this.ws.close();
    } catch {
      // Ignore shutdown close errors.
    }
  }
}

function paethPredictor(a, b, c) {
  const p = a + b - c;
  const pa = Math.abs(p - a);
  const pb = Math.abs(p - b);
  const pc = Math.abs(p - c);
  if (pa <= pb && pa <= pc) return a;
  if (pb <= pc) return b;
  return c;
}

// Decodes an 8-bit non-interlaced RGB/RGBA PNG and computes basic pixel stats.
function inspectPng(buf) {
  const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  if (buf.length < 24 || !buf.subarray(0, 8).equals(sig)) {
    throw new Error('Screenshot is not a valid PNG');
  }
  let width = 0;
  let height = 0;
  let bitDepth = 0;
  let colorType = 0;
  const idatChunks = [];
  let offset = 8;
  while (offset + 12 <= buf.length) {
    const len = buf.readUInt32BE(offset);
    const type = buf.subarray(offset + 4, offset + 8).toString('ascii');
    const data = buf.subarray(offset + 8, offset + 8 + len);
    if (type === 'IHDR') {
      width = data.readUInt32BE(0);
      height = data.readUInt32BE(4);
      bitDepth = data[8];
      colorType = data[9];
    } else if (type === 'IDAT') {
      idatChunks.push(data);
    } else if (type === 'IEND') {
      break;
    }
    offset += 12 + len;
  }
  if (bitDepth !== 8 || (colorType !== 2 && colorType !== 6)) {
    throw new Error(`Unsupported PNG format: bitDepth=${bitDepth}, colorType=${colorType}`);
  }
  const bpp = colorType === 6 ? 4 : 3;
  const stride = width * bpp;
  const raw = zlib.inflateSync(Buffer.concat(idatChunks));
  const recon = new Uint8Array(height * stride);

  for (let y = 0; y < height; y += 1) {
    const filter = raw[y * (stride + 1)];
    const srcOff = y * (stride + 1) + 1;
    const dstOff = y * stride;
    for (let x = 0; x < stride; x += 1) {
      const val = raw[srcOff + x];
      const a = x >= bpp ? recon[dstOff + x - bpp] : 0;
      const b = y > 0 ? recon[dstOff - stride + x] : 0;
      const c = x >= bpp && y > 0 ? recon[dstOff - stride + x - bpp] : 0;
      let out = val;
      if (filter === 1) out = (val + a) & 0xff;
      else if (filter === 2) out = (val + b) & 0xff;
      else if (filter === 3) out = (val + ((a + b) >> 1)) & 0xff;
      else if (filter === 4) out = (val + paethPredictor(a, b, c)) & 0xff;
      recon[dstOff + x] = out;
    }
  }

  const totalPixels = width * height;
  const bgR = recon[0];
  const bgG = recon[1];
  const bgB = recon[2];
  let sum = 0;
  let sumSq = 0;
  let nonBg = 0;
  for (let i = 0; i < totalPixels; i += 1) {
    const p = i * bpp;
    const r = recon[p];
    const g = recon[p + 1];
    const b = recon[p + 2];
    const luma = (r + g + b) / 3;
    sum += luma;
    sumSq += luma * luma;
    if (Math.abs(r - bgR) + Math.abs(g - bgG) + Math.abs(b - bgB) > 12) {
      nonBg += 1;
    }
  }
  const mean = sum / totalPixels;
  const variance = Math.max(0, sumSq / totalPixels - mean * mean);
  return {
    width,
    height,
    mean,
    stddev: Math.sqrt(variance),
    nonBgRatio: nonBg / totalPixels,
  };
}

function formatRemoteArg(arg) {
  if (arg.value !== undefined) return String(arg.value);
  if (arg.description !== undefined) return String(arg.description);
  return `[${arg.type}]`;
}

function withTimeout(promise, ms, label) {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`Timed out after ${ms}ms waiting for ${label}`)), ms);
    promise.then(
      (v) => {
        clearTimeout(timer);
        resolve(v);
      },
      (e) => {
        clearTimeout(timer);
        reject(e);
      },
    );
  });
}

async function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  if (!fs.existsSync(path.join(args.dir, 'index.html'))) {
    throw new Error(`Missing index.html in ${args.dir}; run make webgpu-build first`);
  }

  const chromeBin = findChrome();
  const userDataDir = fs.mkdtempSync(path.join(os.tmpdir(), 'bcd-webgpu-chrome-'));
  const { server, port } = await startStaticServer(args.dir);
  const chrome = launchChrome(chromeBin, userDataDir);
  let cdp = null;

  try {
    const browserWsUrl = await withTimeout(chrome.wsEndpointPromise, 15000, 'Chrome DevTools endpoint');
    const debugPort = new URL(browserWsUrl).port;
    const targetsResp = await withTimeout(fetch(`http://127.0.0.1:${debugPort}/json/list`), 5000, 'CDP target list');
    const targets = await targetsResp.json();
    const pageTarget = targets.find((t) => t.type === 'page' && t.webSocketDebuggerUrl);
    if (!pageTarget) {
      throw new Error(`No inspectable page target found: ${JSON.stringify(targets)}`);
    }

    cdp = new CdpClient(pageTarget.webSocketDebuggerUrl);
    await cdp.send('Runtime.enable');
    await cdp.send('Log.enable');
    await cdp.send('Page.enable');
    await cdp.send('Emulation.setDeviceMetricsOverride', {
      width: 1280,
      height: 720,
      deviceScaleFactor: 1,
      mobile: false,
    });

    const consoleEntries = [];
    const errors = [];
    let adapterLine = null;
    let backendKind = null;

    const recordMessage = (source, level, text) => {
      consoleEntries.push({ source, level, text });
      if (/AdapterInfo/i.test(text)) {
        adapterLine = text;
        if (/BrowserWebGpu/i.test(text)) backendKind = 'BrowserWebGpu';
        else if (/backend:\s*Gl\b/i.test(text)) backendKind = 'Gl';
      }
      if (
        level === 'error' ||
        FATAL_PATTERNS.some((re) => re.test(text))
      ) {
        if (!text.includes('Using exceptions for control flow')) {
          errors.push(`[${source}:${level}] ${text}`);
        }
      }
    };

    cdp.on('Runtime.consoleAPICalled', (params) => {
      const text = (params.args || []).map(formatRemoteArg).join(' ');
      recordMessage('console', params.type, text);
    });

    cdp.on('Log.entryAdded', (params) => {
      const entry = params.entry || {};
      recordMessage(`log:${entry.source || 'browser'}`, entry.level || 'info', entry.text || '');
    });

    cdp.on('Runtime.exceptionThrown', (params) => {
      const details = params.exceptionDetails || {};
      const text = details.exception?.description || details.text || JSON.stringify(details);
      recordMessage('exception', 'error', text);
    });

    const url = `http://127.0.0.1:${port}/`;
    await cdp.send('Page.navigate', { url });

    const deadline = Date.now() + args.timeoutSecs * 1000;
    let canvasInfo = null;

    while (Date.now() < deadline) {
      if (errors.length > 0) break;
      if (backendKind === 'Gl') {
        errors.push(`Bevy fell back to WebGL instead of BrowserWebGpu: ${adapterLine}`);
        break;
      }
      const evalRes = await cdp.send('Runtime.evaluate', {
        expression: `(() => {
          const c = document.querySelector('canvas');
          return {
            hasNavigatorGpu: Boolean(navigator.gpu),
            canvasWidth: c ? c.width : 0,
            canvasHeight: c ? c.height : 0
          };
        })()`,
        returnByValue: true,
      });
      const val = evalRes.result?.value || {};
      if (!val.hasNavigatorGpu) {
        errors.push('navigator.gpu is unavailable in this Chrome session');
        break;
      }
      if (backendKind === 'BrowserWebGpu' && val.canvasWidth > 0 && val.canvasHeight > 0) {
        canvasInfo = val;
        break;
      }
      await sleep(250);
    }

    if (errors.length === 0 && !canvasInfo) {
      errors.push(
        `Timed out after ${args.timeoutSecs}s waiting for BrowserWebGpu adapter and canvas (backend=${backendKind}, adapter=${adapterLine || 'none'})`,
      );
    }

    if (errors.length === 0) {
      // Wait for multiple rendered animation frames so all 2D/SDF render pipelines compile and draw.
      const remainingMs = Math.max(2000, deadline - Date.now());
      await withTimeout(
        cdp.send('Runtime.evaluate', {
          expression: `new Promise((resolve) => {
            let count = 0;
            function step() {
              count += 1;
              if (count >= ${args.frames}) resolve(count);
              else requestAnimationFrame(step);
            }
            requestAnimationFrame(step);
          })`,
          awaitPromise: true,
          returnByValue: true,
        }),
        remainingMs,
        `${args.frames} animation frames`,
      );
      await sleep(500);
    }

    for (const line of chrome.stderrLines) {
      if (FATAL_PATTERNS.some((re) => re.test(line))) {
        errors.push(`[chrome-stderr] ${line}`);
      }
    }

    let stats = null;
    if (errors.length === 0) {
      const shot = await cdp.send('Page.captureScreenshot', { format: 'png' });
      const pngBuf = Buffer.from(shot.data, 'base64');
      fs.writeFileSync(args.screenshot, pngBuf);
      stats = inspectPng(pngBuf);
      if (stats.width < 640 || stats.height < 360) {
        errors.push(`Unexpected screenshot dimensions: ${stats.width}x${stats.height}`);
      }
      if (stats.stddev <= 2.0 || stats.nonBgRatio <= 0.01) {
        errors.push(
          `Rendered frame looks blank or uniform (mean=${stats.mean.toFixed(2)}, stddev=${stats.stddev.toFixed(2)}, nonBgRatio=${(stats.nonBgRatio * 100).toFixed(2)}%)`,
        );
      }
    }

    if (errors.length > 0) {
      console.error('WebGPU verification FAILED:');
      for (const err of errors) console.error(`  - ${err}`);
      console.error('Recent console entries:');
      for (const entry of consoleEntries.slice(-20)) {
        console.error(`  [${entry.source}:${entry.level}] ${entry.text}`);
      }
      process.exitCode = 1;
      return;
    }

    console.log(
      `WebGPU verification PASSED: backend=${backendKind}, canvas=${canvasInfo.canvasWidth}x${canvasInfo.canvasHeight}, frames>=${args.frames}, mean=${stats.mean.toFixed(2)}, stddev=${stats.stddev.toFixed(2)}, nonBg=${(stats.nonBgRatio * 100).toFixed(1)}%, errors=0`,
    );
    console.log(`Adapter: ${adapterLine}`);
    console.log(`Screenshot: ${args.screenshot}`);
  } finally {
    if (cdp) cdp.close();
    server.close();
    if (!chrome.proc.killed) {
      chrome.proc.kill('SIGTERM');
      await sleep(200);
      if (chrome.proc.exitCode === null) chrome.proc.kill('SIGKILL');
    }
    fs.rmSync(userDataDir, { recursive: true, force: true });
  }
}

main().catch((err) => {
  console.error(err?.stack || String(err));
  process.exit(1);
});
