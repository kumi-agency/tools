const { app, BrowserWindow, screen } = require('electron');
const fs = require('fs');
const os = require('os');
const path = require('path');

const dir = path.join(os.homedir(), 'aui-probe-results', 'ipc', 'electron');
fs.mkdirSync(dir, { recursive: true });
let win, cover, ack = 0, fires = 0, busy = false;

function handle(op, arg) {
  if (op === 'activate') { app.focus({ steal: true }); win.show(); win.focus(); }
  else if (op === 'state') {
    if (arg === 'minimize') win.minimize();
    if (arg === 'hide' && app.hide) app.hide();
    if (arg === 'cover') {
      const b = win.getBounds();
      cover = new BrowserWindow({
        x: b.x - 30, y: b.y - 30, width: b.width + 60, height: b.height + 60,
        frame: false, show: false, focusable: false, backgroundColor: '#808080',
      });
      cover.showInactive();
    }
    if (arg === 'restore') {
      if (cover) { cover.destroy(); cover = null; }
      if (win.isMinimized()) win.restore();
      win.showInactive();
    }
  } else if (op === 'reset') win.webContents.executeJavaScript(`probe.reset(${JSON.stringify(arg)})`);
  else if (op === 'quit') app.quit();
}

function writeState(s) {
  const tmp = path.join(dir, 'state.tmp');
  fs.writeFileSync(tmp, JSON.stringify(s));
  fs.renameSync(tmp, path.join(dir, 'state.json'));
}

async function poll() {
  if (busy || !win || win.isDestroyed()) return;
  busy = true;
  try {
    fires += 1;
    let wrote = false;
    try {
      const c = JSON.parse(fs.readFileSync(path.join(dir, 'cmd.json'), 'utf8'));
      if (c.id > ack) { ack = c.id; handle(c.op, c.arg); wrote = true; }
    } catch {  }
    if (fires % 2 && !wrote) return;
    const tick = (fires >> 1) & 0xff;
    const page = await win.webContents.executeJavaScript(`probe.state(${tick})`);
    const c = win.getContentBounds();
    const abs = (r) => r && [c.x + r[0], c.y + r[1], r[2], r[3]];
    const map = (o) => Object.fromEntries(Object.entries(o).map(([k, r]) => [k, abs(r)]));
    const b = win.getBounds();
    writeState({
      ack, tick, pid: process.pid, bundle: 'com.github.Electron',
      kinds: ['cover', 'minimize', 'hide'],
      main: {
        id: Number(win.getMediaSourceId().split(':')[1]),
        frame: [b.x, b.y, b.width, b.height],
        scale: screen.getDisplayMatching(b).scaleFactor,
      },
      marks: { ...map(page.marks), child: null },
      controls: map(page.controls),
      model: page.model,
    });
  } catch (e) {
    if (!app.isQuittingNow) console.error(e.message);
  } finally { busy = false; }
}

app.on('before-quit', () => { app.isQuittingNow = true; });
app.whenReady().then(async () => {
  win = new BrowserWindow({
    x: 100, y: 80, width: 1000, height: 650, show: false, title: 'aui-probe Electron',
    webPreferences: { nodeIntegration: true, contextIsolation: false, backgroundThrottling: false },
  });
  win.webContents.on('will-navigate', (e) => e.preventDefault());
  win.webContents.setWindowOpenHandler(() => ({ action: 'deny' }));
  await win.loadFile(path.join(__dirname, 'index.html'));
  win.showInactive();
  setInterval(poll, 50);
});
app.on('window-all-closed', () => app.quit());
