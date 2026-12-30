'use strict';
// Build with cargo build --release --bin f1-engineer. Requires Playwright with installed Chromium or CHROME_PATH.
// All requests use the real local server. The UDP fixture creates two cars, no game needed.
const { chromium } = require('playwright');
const assert = require('node:assert/strict');
const net = require('node:net');
const dgram = require('node:dgram');
const { once } = require('node:events');
const { spawn } = require('node:child_process');
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { setTimeout: delay } = require('node:timers/promises');

const host = '127.0.0.1';
async function freePort(udp) {
  const socket = udp ? dgram.createSocket('udp4') : net.createServer();
  if (udp) socket.bind(0, host);
  else socket.listen(0, host);
  await once(socket, 'listening');
  const { port } = socket.address();
  await new Promise(resolve => socket.close(resolve));
  return port;
}

async function waitForServer(url, udpPort, proc) {
  for (let n = 0; n < 120; n++) {
    assert.equal(proc.exitCode, null, 'Standalone process stopped');
    try {
      const response = await fetch(url + '/api/v1/health', { signal: AbortSignal.timeout(1000) });
      const h = await response.json();
      if (h.standalone && h.udp_port === udpPort) return;
    } catch { /* HTTP may not be listening yet. */ }
    await delay(100);
  }
  throw Error('Standalone server failed to bind');
}

function racePackets() {
  function packet(kind, size) {
    const b = Buffer.alloc(size);
    b.writeUInt16LE(2025);
    b.set([25,1,0,1,kind], 2);
    b.writeBigUInt64LE(202500n, 7);
    b.set([1,255], 27); // Player is car index 1
    return b;
  }
  const session = packet(1, 753);
  session.set([0,30,22,52], 29);
  session.writeUInt16LE(5891, 33);
  session.set([15,7], 35);
  session[29+125] = 1;
  const roster = packet(4, 30+22*57);
  roster[29] = 2;
  roster[30+5] = 16;
  roster.write('HiddenTag', 30+7); // Privacy flags are off
  const laps = packet(2, 29+22*57+2);
  for (let index = 0; index < 2; index++) {
    const offset = 29+57*index;
    laps.writeUInt32LE(12000, offset+4);
    laps.writeUInt16LE(1200*index, offset+14);
    laps.writeUInt16LE(1200*index, offset+17);
    laps.writeFloatLE(812.5, offset+20);
    laps.set([index+1,7], offset+32);
    laps.set([4,2], offset+44);
  }
  return [session, roster, laps];
}

async function exercise(browser, url, udpPort) {
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  page.setDefaultTimeout(10000);
  const failures = [];
  page.on('pageerror', error => failures.push(error.message));
  page.on('console', msg => { if (msg.type() === 'error') failures.push(msg.text()); });
  page.on('response', res => {
    if (res.status() >= 400) failures.push(res.status() + ' ' + res.url());
  });
  const tab = name => page.click('nav [data-tab="' + name + '"]');
  const has = (selector, text) => page.locator(selector).filter({ hasText: text }).first().waitFor();
  const assertFits = async () => {
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth),
      'Page has horizontal overflow');
  };
  await page.goto(url);
  await has('#hero', host + ':' + udpPort);
  await page.click('#lang');
  await has('nav','Settings');
  await tab('settings');
  await page.selectOption('#f_engineer_style','technical');
  const saved = page.waitForResponse(r => r.url().endsWith('/settings') && r.request().method() === 'POST');
  await page.click('#save');
  assert.equal((await saved).status(), 200);
  await has('#toast','Settings saved');
  const config = await (await page.request.get(url + '/api/v1/settings')).json();
  assert.equal(config.engineer_style,'technical');
  assert.equal(config.engineer_mode,'mcp_only');
  await tab('laps');
  await has('#lapTable','Complete a lap');
  await tab('live');
  await page.fill('#question','Is the pit window open?');
  await page.click('#send');
  await has('#radios','Is the pit window open?');
  const sender = dgram.createSocket('udp4');
  let frame = 0;
  const packets = racePackets();
  function transmit() {
    for (const b of packets) {
      b.writeFloatLE(++frame/60, 15);
      b.writeUInt32LE(frame, 19);
      b.writeUInt32LE(frame, 23);
      sender.send(b,udpPort,host);
    }
  }
  transmit();
  const timer = setInterval(transmit, 250);
  try {
    await has('#hero', 'MULTIPLAYER');
    await has('#rivals', '#16');
    assert(!(await page.innerText('body')).includes('HiddenTag'), 'Restricted ID leaked');
    await page.selectOption('#pitCar','0');
    await page.fill('#pitGain','0.8');
    await page.fill('#pitOffset','2');
    await page.fill('#pitLoss','20');
    await has('#pitResult','0.40 s ahead');
    await has('#pitResult','2.80 s behind');
    await has('#pitResult','21.20 s');
    await page.selectOption('#pitMode','sc');
    assert.equal(await page.inputValue('#pitLoss'),'', 'Green flag pit loss reused under SC');
    await page.selectOption('#pitMode','green');
    await has('#pitResult','21.20 s');
    await assertFits();
    await page.setViewportSize({ width: 375, height: 812 });
    for (const name of ['settings','laps','live']) {
      await tab(name);
      await assertFits();
    }
    await page.click('#lang');
    await has('#pitResult','0.40 s 领先');
    assert.deepEqual(failures,[]);
  } finally {
    clearInterval(timer);
    sender.close();
  }
}

async function main() {
  const binary = path.resolve('target/release',process.platform === 'win32' ? 'f1-engineer.exe' : 'f1-engineer');
  await fs.access(binary);
  const [port,udp] = await Promise.all([freePort(false), freePort(true)]);
  const url = 'http://' + host + ':' + port;
  const folder = await fs.mkdtemp(path.join(os.tmpdir(),'f1-browser-'));
  let proc,browser;
  try {
    await fs.writeFile(path.join(folder,'config.json'), JSON.stringify({
      mcp_http_port:port, udp_port:udp, engineer_mode:'mcp_only', tts_provider:'text_only',
      auto_strategy_enabled:false, race_memory_enabled:false, race_memory_auto_profile_reflection:false
    }));
    proc = spawn(binary,['--no-browser','--data-dir',folder], { stdio:['pipe','inherit','inherit'] });
    await once(proc,'spawn');
    await waitForServer(url, udp, proc);
    browser = await chromium.launch({ headless:true, executablePath:process.env.CHROME_PATH || undefined });
    await exercise(browser,url,udp);
    console.log('Dashboard UI, isolated configuration, radio, race telemetry and pit scenarios passed.');
  } finally {
    if (browser) await browser.close();
    if (proc?.pid && proc.exitCode === null && !proc.signalCode) {
      const stop = once(proc,'exit');
      const timeout = setTimeout(() => proc.kill(),10000);
      proc.stdin.end('quit\n');
      await stop;
      clearTimeout(timeout);
    }
    await fs.rm(folder,{recursive:true,force:true,maxRetries:3});
    if (proc?.pid) assert.equal(proc.exitCode,0,'Unexpected shutdown');
  }
}
main().catch(error=>{console.error(error);process.exitCode=1;});
