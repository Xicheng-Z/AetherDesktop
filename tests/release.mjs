// Local integration runner for Aether's own WebView2 controls. Node 24+, Windows x64.
// No global click or keyboard injection. The disposable browser profile is private
// to this run. Product builds never request a debugging port.
import { spawn, execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { setTimeout as delay } from 'node:timers/promises'
import { join, resolve, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'
import {
  readFileSync,
  existsSync,
  writeFileSync,
  appendFileSync,
  mkdirSync,
  copyFileSync,
} from 'node:fs'
import assert from 'node:assert/strict'
const here = dirname(fileURLToPath(import.meta.url))
const [exe, probe, folder, suite = 'boot'] = process.argv.slice(2)
assert(
  exe && probe && folder && !existsSync(folder),
  'supply release EXE, compiled LayoutProbe.exe, NEW directory, suite',
)
if (existsSync(join(dirname(resolve(folder)), '.stop-after-case')))
  throw Error('batch paused before next isolated case')
const root = resolve(folder),
  bin = join(root, 'aether-desktop.exe')
mkdirSync(root, { recursive: true })
copyFileSync(exe, bin)
writeFileSync(join(root, 'portable.flag'), '')
writeFileSync(join(root, 'probe-only.flag'), '')
const digest = createHash('sha256').update(readFileSync(bin)).digest('hex')
const probes = [
  'LayoutProbe',
  'WriterProbe',
  'SlowProbe',
  'PairProbe',
  'LabProbe',
  'EditorProbe',
  'MediaProbe',
  'BackdropProbe',
]
for (const name of probes) {
  const p = join(root, name + '.exe')
  copyFileSync(probe, p)
  for (const ext of ['trace', 'guard', ...(['LayoutProbe', 'PairProbe'].includes(name) ? ['pair'] : [])])
    writeFileSync(p + '.' + ext, '')
}
const log = (...args) => {
  const line = [new Date().toISOString(), ...args].join(' ')
  console.log(line)
  appendFileSync(join(root, 'checks.txt'), line + '\n')
}
const trace = join(root, 'trace.jsonl')
function inspect(step) {
  execFileSync('py', ['-X', 'utf8', join(here, 'readback.py'), root, step, '--output', trace], {
    windowsHide: true,
  })
  return JSON.parse(readFileSync(trace, 'utf8').trim().split('\n').at(-1))
}
async function until(test, description, timeout = 5000) {
  const end = Date.now() + timeout
  do {
    const found = await test()
    if (found) return found
    await delay(65)
  } while (Date.now() < end)
  throw Error('timeout: ' + description)
}
class Surface {
  constructor(url) {
    assert(/^ws:\/\/(127\.0\.0\.1|localhost):\d+\/devtools\/page\//.test(url))
    this.sock = new WebSocket(url)
    this.seq = 0
    this.replies = new Map()
    this.ready = new Promise((ok, fail) => {
      this.sock.onopen = ok
      this.sock.onerror = () => fail(Error('WebView2 test socket failed'))
    })
    this.sock.onmessage = (e) => {
      const o = JSON.parse(e.data)
      if (this.replies.has(o.id)) {
        this.replies.get(o.id)(o)
        this.replies.delete(o.id)
      }
      if (o.method === 'Runtime.exceptionThrown')
        log(
          'runtime exception',
          o.params.exceptionDetails.text,
          o.params.exceptionDetails.exception?.description?.slice(0, 120),
        )
      if (o.method === 'Runtime.consoleAPICalled' && o.params.type === 'error')
        log('render error', o.params.args[0]?.description?.slice(0, 120))
    }
  }
  async cmd(method, params = {}) {
    await this.ready
    assert.equal(this.sock.readyState, 1)
    const id = ++this.seq
    this.sock.send(JSON.stringify({ id, method, params }))
    return new Promise((ok, fail) => {
      const timer = setTimeout(() => fail(Error('no response: ' + method)), 10000)
      this.replies.set(id, (o) => {
        clearTimeout(timer)
        if (o.error) fail(Error(o.error.message))
        else ok(o.result)
      })
    })
  }
  async dom(expression) {
    const { result, exceptionDetails } = await this.cmd('Runtime.evaluate', {
      expression,
      returnByValue: true,
      awaitPromise: true,
    })
    if (exceptionDetails) throw Error(exceptionDetails.exception?.description || exceptionDetails.text)
    return result.value
  }
  async has(selector) {
    return this.dom('Boolean(document.querySelector(' + JSON.stringify(selector) + '))')
  }
  async wait(selector, ms) {
    await until(() => this.has(selector), selector, ms)
  }
  async box(selector, index = 0) {
    return this.dom(
      '(' +
        ((sel, i) => {
          const el = document.querySelectorAll(sel)[i]
          if (!el) return null
          el.scrollIntoView({ block: 'nearest', inline: 'nearest' })
          const b = el.getBoundingClientRect(),
            x = b.x + b.width / 2,
            y = b.y + b.height / 2
          return {
            x,
            y,
            w: b.width,
            h: b.height,
            enabled: !el.disabled,
            hit: el.contains(document.elementFromPoint(x, y)),
          }
        }) +
        ')(' +
        JSON.stringify(selector) +
        ',' +
        index +
        ')',
    )
  }
  async mouse(type, point, button = 'left', buttons = 0) {
    const { x, y } = point
    await this.cmd('Input.dispatchMouseEvent', {
      type,
      x,
      y,
      button,
      buttons,
      clickCount: type === 'mouseMoved' ? 0 : 1,
    })
  }
  async click(sel, i = 0, button = 'left') {
    const box = await until(
      async () => {
        const b = await this.box(sel, i)
        return b?.enabled && b.hit ? b : null
      },
      'clickable ' + sel,
      2900,
    )
    await this.mouse('mouseMoved', box, 'none')
    await this.mouse('mousePressed', box, button, button === 'left' ? 1 : 2)
    await this.mouse('mouseReleased', box, button)
    await delay(140)
  }
  async button(label) {
    const i = await this.dom(
      'Array.from(document.querySelectorAll("button")).findIndex(b=>b.textContent.trim()===' +
        JSON.stringify(label) +
        ')',
    )
    assert(i >= 0, 'missing button ' + label)
    await this.click('button', i)
  }
  async shot(name) {
    await delay(230)
    const data = await this.cmd('Page.captureScreenshot', { format: 'png', fromSurface: true })
    writeFileSync(join(root, name + '.png'), Buffer.from(data.data, 'base64'))
  }
  async key(key, code, vk, modifiers = 0) {
    for (const type of ['keyDown', 'keyUp'])
      await this.cmd('Input.dispatchKeyEvent', { type, key, code, windowsVirtualKeyCode: vk, modifiers })
    await delay(90)
  }
  async field(sel, text) {
    await this.click(sel)
    await this.key('a', 'KeyA', 65, 2)
    await this.cmd('Input.insertText', { text: String(text) })
    await delay(100)
  }
  async select(sel, value, i = 0) {
    const v = await this.dom(
      '(' +
        ((sel, index, value) => {
          const el = document.querySelectorAll(sel)[index]
          const opt = Array.from(el.options).find((o) => o.value === value)
          if (!opt || opt.disabled || el.disabled) return false
          el.value = value
          el.dispatchEvent(new Event('change', { bubbles: true }))
          return true
        }) +
        ')(' +
        JSON.stringify(sel) +
        ',' +
        i +
        ',' +
        JSON.stringify(String(value)) +
        ')',
    )
    assert(v, 'select ' + sel)
    await delay(130)
  }
  async drag(sel, i, dx, dy) {
    const b = await this.box(sel, i)
    assert(b?.hit && b.enabled, 'drag ' + sel)
    await this.mouse('mousePressed', b, 'left', 1)
    for (let j = 1; j <= 14; j++) {
      await this.mouse('mouseMoved', { x: b.x + (dx * j) / 14, y: b.y + (dy * j) / 14 }, 'left', 1)
      await delay(10)
    }
    await this.mouse('mouseReleased', { x: b.x + dx, y: b.y + dy })
    await delay(250)
  }
}
let app, ui, dock
let sockets = []
let mediaPort
async function wallSurface() {
  const item = await until(async () => {
    const all = await (await fetch('http://127.0.0.1:' + mediaPort + '/json/list')).json()
    return all.find((p) => p.type === 'page' && p.url === 'http://tauri.localhost/wall.html')
  }, 'local wallpaper page')
  const view = new Surface(item.webSocketDebuggerUrl)
  sockets.push(view)
  await view.cmd('Runtime.enable')
  return view
}
async function captureMedia(suffix) {
  assert(/^[a-zA-Z0-9_-]+$/.test(suffix))
  await delay(300)
  nativeCheck('media', suffix)
}
const started = []
function fixture(name) {
  assert(probes.includes(name))
  const child = spawn(join(root, name + '.exe'), [], { cwd: root, windowsHide: false, stdio: 'ignore' })
  started.push(child)
  return child
}
async function probeDo(name, command, slot = 1) {
  assert(probes.includes(name))
  writeFileSync(join(root, name + '.exe.' + slot + '.test'), Date.now() + '|' + command)
  await delay(280)
}
async function start(args = ['--settings'], hardware = false) {
  assert(!app || app.exitCode !== null)
  const portFile = join(
    root,
    'data',
    hardware ? 'WebView2-Hardware' : 'WebView2',
    'EBWebView',
    'DevToolsActivePort',
  )
  const stamp = existsSync(portFile) ? readFileSync(portFile, 'utf8') : ''
  app = spawn(bin, [...args, '--diagnostics', '--probe-only'], {
    cwd: root,
    env: {
      ...process.env,
      AETHER_PROBE_ONLY: '1',
      AETHER_ENGINE_TEST: ['auto-engine', 'auto-quality', 'auto-sync'].includes(suite)
        ? 'builtin-scene'
        : '',
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:
        '--remote-debugging-port=0 --remote-debugging-address=127.0.0.1',
    },
    windowsHide: true,
    stdio: 'ignore',
  })
  const address = await until(
    () => {
      assert(app.exitCode === null, 'check whether Aether is already running')
      const now = existsSync(portFile) ? readFileSync(portFile, 'utf8') : ''
      return now && now !== stamp && now.split('\n')[0].trim()
    },
    'private test profile port',
    8500,
  )
  assert(/^\d+$/.test(address))
  mediaPort = address
  const pages = await until(async () => {
    const all = await (await fetch('http://127.0.0.1:' + address + '/json/list')).json()
    const local = all.filter((p) => p.type === 'page' && p.url === 'http://tauri.localhost/')
    return local.length === 2 && local
  }, 'Aether pages')
  for (const p of pages) {
    const s = new Surface(p.webSocketDebuggerUrl)
    sockets.push(s)
    await s.cmd('Runtime.enable')
    const name = await until(() => s.dom('document.documentElement?.dataset.view'), 'surface')
    if (name === 'dock') dock = s
    else if (name === 'main') ui = s
  }
  assert(ui && dock)
  await delay(800)
  const x = inspect('boot')
  assert(x.windows.some((w) => w.pid === app.pid && w.name === 'Aether Desktop'))
  assert.equal(x.sha256, digest)
  assert.equal(x.metrics.probe_only, 1, 'must use isolated binary')
  const scoped = await ui.dom(
    "window.__TAURI_INTERNALS__.invoke('list_windows').then(ws=>ws.map(w=>w.app.path))",
  )
  assert(
    scoped.every((path) =>
      probes.some((n) => path.toLowerCase() === join(root, n + '.exe').toLowerCase()),
    ),
    'foreign window in enumeration',
  )
  log('PASS restricted enumeration', scoped.length)
  if (!suite.startsWith('auto') && suite !== 'boot' && !x.stage.length) {
    const cfg = await ui.dom("window.__TAURI_INTERNALS__.invoke('snapshot').then(s=>s.profile.settings)")
    if (cfg.stageAuto) {
      await ui.dom(
        "window.__TAURI_INTERNALS__.invoke('preferences',{settings:" +
          JSON.stringify({ ...cfg, stageAuto: false, stageDesktop: false }) +
          '})',
      )
      await delay(210)
    }
  }
  // Synthetic input sent directly to a WebView does not necessarily give
  // Windows foreground ownership. Use the verified, registered selector
  // shortcut before exercising transient UI that dismisses on loss of focus.
  if (
    [
      'gpu',
      'files',
      'dock',
      'demo',
      'auto-flight',
      'auto-engine',
      'auto-desktop',
      'auto-media',
      'auto-many',
      'auto-empty',
    ].includes(suite) &&
    !x.windows.some((w) => w.name === 'Aether Desktop' && w.active)
  ) {
    nativeCheck('panel')
    await ui.wait('.surface.spaces')
    await delay(260)
    const current = inspect('verified-selector-focus')
    assert(
      current.windows.some((w) => w.name === 'Aether Desktop' && w.active),
      'selector not foreground',
    )
    log('PASS foreground obtained with verified Ctrl+Alt+D')
  }
  log(
    'boot',
    app.pid,
    x.metrics?.registered_launcher,
    'launcher',
    x.metrics?.registered_switch,
    'spaces',
  )
}
async function finish() {
  if (app && app.exitCode === null) {
    const controller = dock?.sock.readyState === 1 ? dock : ui
    if (controller && controller.sock.readyState === 1) {
      // The hidden settings page may be suspended. The Dock stays responsive.
      // Exit through the same local command as the explicit Exit button.
      try {
        await controller.cmd('Runtime.evaluate', {
          expression: "void window.__TAURI_INTERNALS__.invoke('control',{action:'exit'})",
        })
      } catch {}
    }
    for (let i = 0; i < 32 && app.exitCode === null; i++) await delay(100)
    if (app.exitCode === null) {
      log('FAIL controlled teardown: child did not exit normally')
      app.kill()
    }
  }
  for (const s of sockets) s.sock.close()
  sockets = []
  ui = dock = null
  await delay(350)
  const end = inspect('exit')
  assert.equal(end.running, 0, 'clean release exit')
}
const probeItems = (data, name = 'LayoutProbe') =>
  data.windows.filter((w) => w.name === name).sort((a, b) => a.hwnd - b.hwnd)
const rectangles = (data, name) => probeItems(data, name).map((w) => [w.hwnd, ...w.rect])
const slotRects = (items) => items.map((x) => x.slice(1, 6)).sort((a, b) => a[0] - b[0])
const panelOpen = () => ui.has('.surface')
async function spaces() {
  if (await ui.has('.center')) await ui.click('nav button', 0)
  else await dock.click('[aria-label="工作空间"]')
  await ui.wait('.space-grid,.live-layout')
}
async function restoreClean() {
  await until(async () => !(await panelOpen()), 'panel should close on verified restore')
  await delay(180)
}
async function capture(name, program = 'LayoutProbe', pair = true, key = '9', quiet = false) {
  const selector = '.window-item[title$=' + JSON.stringify(join(root, program + '.exe')) + ']'
  await ui.button('新建')
  await ui.wait(selector)
  const count = await ui.dom('document.querySelectorAll(' + JSON.stringify(selector) + ').length')
  assert.equal(count, pair ? 2 : 1)
  assert.equal(await ui.dom('document.querySelectorAll(".window-item[aria-pressed=true]").length'), 0)
  await ui.field('input[placeholder="为工作空间命名"]', name)
  await ui.click('[aria-label="code"]')
  await ui.click('[aria-label="#9D87FA"]')
  for (let i = 0; i < count; i++) await ui.click(selector, i)
  if (quiet) await ui.click('[aria-label="专注模式"]')
  await ui.select('[aria-label="工作空间快捷键"]', key)
  assert.equal(
    await ui.dom('document.querySelectorAll(".window-item[aria-pressed=true]").length'),
    count,
  )
  await ui.button('保存布局')
  await delay(420)
  log(
    'after save',
    JSON.stringify(
      await ui.dom(
        '({classes:Array.from(document.querySelectorAll("#root div[class]")).map(n=>n.className).slice(0,22), message:document.querySelector(".toast")?.textContent, saved:(window.document.querySelectorAll(".space-tile").length)})',
      ),
    ),
  )
  await ui.wait('.space-grid')
  const saved = inspect('capture-' + program)
  assert.equal(saved.layouts.at(-1).items.length, count)
  assert(saved.layouts.at(-1).items.every((x) => x[0] === program))
  assert.equal(saved.layouts.at(-1).shortcut, Number(key))
  log('capture', program, count, 'shortcut', key)
  return saved
}
async function layout() {
  fixture('LayoutProbe')
  await delay(500)
  log('probe windows', JSON.stringify(probeItems(inspect('spawn'))))
  await dock.wait('[aria-label="LayoutProbe"][data-count="2"]')
  const before = inspect('original')
  assert.equal(probeItems(before).length, 2)
  await spaces()
  const saved = await capture('双窗工作台')
  assert.deepEqual(slotRects(saved.layouts[0].items), rectangles(before))
  await ui.click('[aria-label="编辑布局"]')
  await ui.wait('.studio')
  await ui.button('均分')
  await ui.drag('.block-win.selected', 0, 16, 0)
  await ui.drag('.grip', 0, -30, -40)
  await ui.field('[aria-label="窗口宽度"]', '960')
  await ui.key('Enter', 'Enter', 13)
  assert.equal(await ui.dom('document.querySelector("[aria-label=窗口宽度]").value'), '960')
  await ui.click('[aria-label="撤销布局编辑"]')
  assert.notEqual(await ui.dom('document.querySelector("[aria-label=窗口宽度]").value'), '960')
  await ui.click('[aria-label="重做布局编辑"]')
  assert.equal(await ui.dom('document.querySelector("[aria-label=窗口宽度]").value'), '960')
  await ui.click('[data-section=look]')
  await ui.wait('[role=alertdialog]')
  await ui.button('取消')
  await ui.wait('.studio')
  await ui.button('均分')
  await ui.click('[title="下移"]')
  await ui.click('[title="上移"]')
  await ui.shot('layout-editor')
  await ui.button('保存更改')
  await ui.wait('.space-grid')
  const grid = inspect('saved-halves')
  assert.deepEqual(rectangles(grid), rectangles(before))
  const split = grid.layouts[0].items
  assert.equal(split[0][2], 0)
  assert.equal(split[1][2], split[0][4])
  assert.equal(split[0][4], split[1][4])
  log('PASS editor geometry undo redo guard save-without-move', JSON.stringify(slotRects(split)))
  await probeDo('LayoutProbe', 'move')
  await probeDo('LayoutProbe', 'move', 2)
  const moved = inspect('displaced')
  assert.notDeepEqual(rectangles(moved), rectangles(before))
  await ui.click('.space-tile .btn')
  await restoreClean()
  const after = inspect('halves')
  assert.deepEqual(rectangles(after), slotRects(split))
  assert.deepEqual(slotRects(after.undo), rectangles(moved))
  assert.equal(after.metrics.verified_windows, 2)
  await spaces()
  await ui.button('上一次布局')
  await restoreClean()
  const undone = inspect('undo-halves')
  assert.deepEqual(rectangles(undone), rectangles(moved))
  assert.equal(undone.undo.length, 0)
  log('PASS restore and undo', JSON.stringify(rectangles(undone)))
  await spaces()
  await ui.click('[aria-label="编辑布局"]')
  await ui.select('[aria-label="窗口状态"]', 'max')
  await ui.click('.studio-scroll button', 1)
  await ui.select('[aria-label="窗口状态"]', 'min')
  await ui.click('[aria-label="专注模式"]')
  await ui.button('保存更改')
  await ui.wait('.space-grid')
  await ui.click('.space-tile .btn')
  await restoreClean()
  const states = inspect('min-max')
  assert(probeItems(states).some((w) => w.zoom) && probeItems(states).some((w) => w.iconic))
  assert(!states.windows.find((w) => w.name === 'Aether Dock').visible)
  // Re-invoking the same isolated EXE asks the existing instance to show Settings.
  await reopen()
  await spaces()
  await ui.button('上一次布局')
  await restoreClean()
  const normal = inspect('undo-states')
  assert.deepEqual(rectangles(normal), rectangles(moved))
  assert(normal.windows.find((w) => w.name === 'Aether Dock').visible)
  log('PASS maximize + minimize + focus, one-step undo restores Dock')
  await spaces()
  await ui.click('[aria-label="编辑布局"]')
  await ui.button('均分')
  await ui.click('[aria-label="专注模式"]')
  await ui.button('保存更改')
  await ui.wait('.space-grid')
  await ui.click('[data-section=keys]')
  await ui.wait('[aria-label="快捷键 · 双窗工作台"]')
  await ui.shot('shortcuts')
  await ui.click('[aria-label="快捷键 · 双窗工作台"]')
  await ui.wait('[aria-label=主键]')
  await ui.select('[aria-label=主键]', 'D')
  await ui.button('保存键位')
  assert(await ui.has('[role=alertdialog]'))
  assert.equal(inspect('collision').layouts[0].shortcut, 9)
  await ui.select('[aria-label=主键]', '8')
  await ui.button('保存键位')
  await delay(320)
  const bound = inspect('custom-key')
  assert.equal(bound.layouts[0].shortcut, 'Ctrl+Alt+8')
  assert.equal(bound.metrics.registered_direct, 1)
  log('PASS key collision + custom binding')
  await ui.button('暂停增强')
  await delay(300)
  assert.equal(inspect('pause').metrics.registered_direct, 0)
  await ui.button('恢复增强')
  await delay(300)
  assert.equal(inspect('resume').metrics.registered_direct, 1)
  log('PASS pause/resume')
  await spaces()
  await ui.shot('workspaces')
  await ui.click('[aria-label=关闭]')
  await restoreClean()
  await delay(6800)
  nativeCheck('direct')
  await delay(870)
  const direct = inspect('direct-with-panel-asleep')
  assert.equal(direct.metrics.direct_switch, 1)
  assert.deepEqual(rectangles(direct), slotRects(split))
  log('PASS independent registered shortcut after idle')
  await spaces()
  await ui.button('上一次布局')
  await restoreClean()
  assert.deepEqual(rectangles(inspect('direct-undo')), rectangles(moved))
  log('PASS direct shortcut undo')
}
async function reopen() {
  const second = spawn(bin, ['--settings'], { cwd: root, windowsHide: true, stdio: 'ignore' })
  await until(() => second.exitCode === 0, 'singleton')
  await ui.wait('.center')
  await delay(250)
}
async function chooseProgram(name) {
  assert(probes.includes(name))
  await ui.wait('.programs')
  await ui.field('.programs input', name)
  const target = '.programs button[title=' + JSON.stringify(join(root, name + '.exe')) + ']'
  await ui.wait(target)
  await ui.click(target)
}
async function live(name, expected = 1) {
  await dock.wait('.task[aria-label="' + name + '"][data-count="' + expected + '"]')
  const data = inspect('live-' + name)
  assert.equal(probeItems(data, name).length, expected)
  return data
}
async function buildProgram(name, expected = 1) {
  fixture(name)
  await live(name, expected)
  await spaces()
  await ui.button('从程序创建')
  await chooseProgram(name)
  await ui.wait('.studio')
  await ui.button('右半屏')
  await ui.button('保存更改')
  await ui.wait('.space-grid')
  const s = inspect('program-layout-' + name)
  const slot = s.layouts.at(-1).items[0]
  assert.equal(slot[0], name)
  assert.equal(slot[1], 0)
  await probeDo(name, 'finish')
  await until(async () => !(await dock.has('.task[aria-label="' + name + '"]')), 'closed ' + name)
  await delay(180)
}
async function missing(name, allow = true) {
  const tile = '.space-tile button[title="恢复 ' + name + '"]'
  await ui.click(tile)
  await ui.wait('.resolve-rows')
  assert.equal(await ui.dom('document.querySelector(".resolve-row select").value'), 'skip')
  assert(await ui.dom('document.querySelector(".pageContent .btn.primary").disabled'))
  assert.equal(probeItems(inspect('missing-' + name), name).length, 0)
  assert.equal(
    await ui.dom('document.querySelector(".resolve-row code").textContent'),
    join(root, name + '.exe'),
  )
  if (allow) {
    await ui.select('.resolve-row select', 'launch')
    await ui.button('确认启动并恢复')
  }
}
async function launchSuite() {
  await buildProgram('WriterProbe')
  await missing('WriterProbe', false)
  await ui.shot('missing')
  await ui.button('返回')
  await ui.wait('.space-grid')
  await missing('WriterProbe', false)
  await ui.select('.resolve-row select', 'launch')
  await ui.shot('launch-confirm')
  await ui.button('确认启动并恢复')
  await restoreClean()
  const after = inspect('verified-launch')
  assert.equal(after.metrics.requested_launches, 1)
  assert.equal(after.metrics.verified_windows, 1)
  assert.equal(probeItems(after, 'WriterProbe').length, 1)
  const only = probeItems(after, 'WriterProbe')[0]
  assert.deepEqual(only.rect, after.layouts[0].items[0].slice(2, 6))
  await spaces()
  await ui.button('上一次布局')
  await restoreClean()
  const undone = inspect('undo-after-launch')
  const survivor = probeItems(undone, 'WriterProbe')[0]
  assert.equal(only.pid, survivor.pid)
  assert.equal(only.hwnd, survivor.hwnd)
  assert.deepEqual(survivor.rect, after.undo[0].slice(2, 6))
  assert.equal(undone.undo.length, 0)
  log(
    'PASS explicit launch + undo keeps process',
    only.pid,
    JSON.stringify(only.rect),
    JSON.stringify(survivor.rect),
  )
  await spaces()
  await ui.click('.space-tile .btn')
  await restoreClean()
  await probeDo('WriterProbe', 'finish')
  await delay(280)
  fixture('WriterProbe')
  await live('WriterProbe')
  await spaces()
  await ui.button('上一次布局')
  await ui.wait('.resolve-rows')
  assert.equal(await ui.dom('document.querySelector(".resolve-row select").options.length'), 1)
  assert(await ui.dom('document.querySelector(".pageContent .btn.primary").disabled'))
  await ui.shot('undo-unavailable')
  await ui.button('返回')
  log('PASS no undo substitution on process replacement')
  await buildProgram('PairProbe', 2)
  await missing('PairProbe')
  await ui.wait('.report-note')
  const multi = inspect('multiple-launch')
  assert.equal(multi.metrics.requested_launches, 1)
  assert.equal(multi.metrics.verified_windows, 0)
  assert.equal(multi.metrics.skipped_windows, 1)
  assert.equal(probeItems(multi, 'PairProbe').length, 2)
  await ui.shot('ambiguous')
  await ui.button('工作空间')
  await ui.wait('.space-grid')
  log('PASS multiple windows from single launch stay in place')
  // Start the slow fixture normally for selection. Its next run has the delay.
  await ui.button('从程序创建')
  await ui.click('[aria-label="关闭程序选择"]')
  await buildProgram('SlowProbe')
  writeFileSync(join(root, 'SlowProbe.exe.slow'), '')
  await missing('SlowProbe')
  await ui.wait('.toast button')
  await delay(260)
  await ui.click('.toast button')
  await ui.wait('.report-note')
  const stopped = inspect('cancel-request')
  assert.equal(stopped.metrics.cancelled, 1)
  assert.equal(stopped.metrics.verified_windows, 0)
  await ui.shot('stopped')
  await ui.button('完成')
  await dock.wait('[aria-label=SlowProbe]', 9200)
  const late = inspect('cancel-late-window')
  assert.deepEqual(probeItems(late, 'SlowProbe')[0].rect, survivor.rect)
  await probeDo('SlowProbe', 'finish')
  log('PASS cancellation preserves late application at its own default position')
  await spaces()
  await missing('SlowProbe')
  await ui.wait('.report-note', 9000)
  const timeout = inspect('launch-timeout')
  assert.equal(timeout.metrics.verified_windows, 0)
  assert.equal(timeout.metrics.skipped_windows, 1)
  assert.equal(timeout.metrics.cancelled, 0)
  assert(timeout.metrics.restore_ms >= 6000)
  await ui.shot('timeout')
  await dock.wait('[aria-label=SlowProbe]')
  assert.deepEqual(probeItems(inspect('timeout-late'), 'SlowProbe')[0].rect, survivor.rect)
  log('PASS 6s timeout without late placement')
}
function nativeCheck(mode, index = 0) {
  execFileSync(
    'py',
    ['-X', 'utf8', join(here, 'check_native.py'), root, String(app.pid), mode, String(index)],
    { windowsHide: true },
  )
}
async function stagePage() {
  if (!(await ui.has('.center'))) await reopen()
  await ui.click('[data-section=stage]')
  await ui.wait('.staging')
}
async function startGroups() {
  for (const [name, n] of [
    ['LayoutProbe', 2],
    ['WriterProbe', 1],
    ['LabProbe', 1],
  ]) {
    fixture(name)
    await live(name, n)
  }
  await stagePage()
  assert(await ui.has('[aria-label="启用台前调度"][aria-checked=true]'))
  await ui.field('[aria-label=筛选窗口]', 'Aether Layout Probe')
  await ui.button('逐窗分组')
  assert.equal(
    await ui.dom(
      'new Set(Array.from(document.querySelectorAll(".stage-entries select"),s=>s.value)).size',
    ),
    4,
  )
  await ui.button('按应用分组')
  assert.equal(
    await ui.dom(
      'new Set(Array.from(document.querySelectorAll(".stage-entries select"),s=>s.value)).size',
    ),
    3,
  )
  const targets = [
    ['LayoutProbe', 1, 0],
    ['LayoutProbe', 1, 1],
    ['WriterProbe', 2, 0],
    ['LabProbe', 3, 0],
  ]
  for (const [name, g, i] of targets) {
    const sel = '.stage-entries label[title=' + JSON.stringify(join(root, name + '.exe')) + '] select'
    await ui.wait(sel)
    await ui.select(sel, g, i)
  }
  const before = inspect('stage-selected')
  assert.equal(
    await ui.dom(
      'Array.from(document.querySelectorAll(".stage-entries select")).filter(el=>el.value!=="0").length',
    ),
    4,
  )
  assert.equal(await ui.dom('document.querySelectorAll(".stage-entries select").length'), 4)
  await ui.shot('stage-setup')
  await ui.button('开始调度')
  await restoreClean()
  await delay(500)
  const current = inspect(suite === 'stage' ? 'stage-start' : 'stage-check')
  assert.equal(current.stage.length, 4)
  assert.equal(current.metrics.stage_unconfirmed, 0)
  assert.equal(current.metrics.stage_verified, 4)
  assert.equal(current.windows.filter((w) => w.name === 'Aether Stage' && w.visible).length, 2)
  assert(probeItems(current).every((w) => !w.iconic))
  for (const name of ['WriterProbe', 'LabProbe']) assert(probeItems(current, name)[0].iconic)
  log(
    'PASS default stage + explicit enrollment',
    current.metrics.stage_verified,
    'previews',
    current.metrics.stage_previews,
  )
  return before
}
const originalMap = (data) =>
  data.windows
    .filter((w) => w.name.endsWith('Probe'))
    .sort((a, b) => a.hwnd - b.hwnd)
    .map((w) => [w.hwnd, w.pid, w.rect, w.zoom, w.iconic])
async function stageSuite() {
  const before = await startGroups()
  await stagePage()
  await ui.shot('stage-active')
  await ui.click('[data-group="2"] .textbtn')
  await restoreClean()
  await delay(520)
  const switched = inspect('stage-switch')
  assert(probeItems(switched).every((w) => w.iconic))
  assert(!probeItems(switched, 'WriterProbe')[0].iconic)
  assert.equal(switched.metrics.stage_unconfirmed, 0)
  log('PASS switch to solo', JSON.stringify(rectangles(switched, 'WriterProbe')))
  await stagePage()
  await ui.click('[data-group="3"] button[title="加入前台组"]')
  await delay(520)
  const joined = inspect('stage-join')
  for (const name of ['WriterProbe', 'LabProbe']) assert(!probeItems(joined, name)[0].iconic)
  assert.equal(joined.metrics.stage_unconfirmed, 0)
  assert.equal(await ui.dom('document.querySelectorAll(".front .member").length'), 2)
  await ui.shot('stage-joined')
  await ui.click('.front [title=拆到独立组]', 1)
  await delay(570)
  const split = inspect('stage-split')
  assert.equal(await ui.dom('document.querySelectorAll(".front .member").length'), 1)
  assert.equal(split.metrics.stage_unconfirmed, 0)
  assert.equal(split.windows.filter((w) => w.name.endsWith('Probe') && !w.iconic).length, 1)
  log('PASS merge and split')
  await ui.button('结束并还原')
  await ui.wait('.stage-picker')
  await delay(480)
  const restored = inspect('stage-ended')
  assert.deepEqual(originalMap(restored), originalMap(before))
  assert.equal(restored.stage.length, 0)
  assert.equal(restored.metrics.stage_restored, 4)
  await ui.click('[aria-label=启用台前调度]')
  await delay(180)
  const off = inspect('stage-disabled')
  assert(!off.settings.stage)
  assert(!off.windows.some((w) => w.name === 'Aether Stage' && w.visible))
  log('PASS end restores all original HWND/PID/rect/states and disable hides cards')
}
async function dockSuite() {
  const name = 'WriterProbe',
    one = '.task[aria-label=WriterProbe]',
    pair = '.task[aria-label=LayoutProbe]'
  const writer = fixture(name)
  await live(name)
  fixture('LayoutProbe')
  await live('LayoutProbe', 2)
  const bar = inspect('dock-on')
  const dockWin = (d) => d.windows.find((w) => w.name === 'Aether Dock')
  const frame = dockWin(bar).rect
  assert(frame[2] > 300)
  log('Dock frame', JSON.stringify(frame))
  await ui.click('[data-section=dock]')
  await ui.button('固定程序')
  await chooseProgram(name)
  await delay(420)
  assert.deepEqual(inspect('pin-first').pins, [name])
  await dock.wait(one + '[data-pinned=true]')
  await dock.click(pair, 0, 'right')
  await ui.wait('.menuhead')
  await ui.button('固定到 Dock')
  await delay(350)
  assert.deepEqual(inspect('pin-second').pins, [name, 'LayoutProbe'])
  await dock.drag(pair, 0, -58, 0)
  assert.deepEqual(inspect('reorder').pins, ['LayoutProbe', name])
  await dock.shot('dock')
  log('PASS pin via settings + right click and drag')
  await dock.click(pair)
  await ui.wait('#menu-list')
  await ui.wait('#menu-list button[title="Aether Layout Probe 2"]')
  await ui.shot('dock-group')
  const expected = await ui.dom("document.querySelectorAll('#menu-list button[title]').length")
  assert.equal(expected, 2)
  await ui.click('#menu-list button[title="Aether Layout Probe 2"]')
  await delay(360)
  const activated = inspect('dock-activate')
  const second = probeItems(activated).find((w) => w.active)
  assert(second && second.rect[0] > 900, 'second probe should have focus')
  await dock.click(one)
  await delay(390)
  assert(probeItems(inspect('dock-single'), name)[0].active)
  await dock.click(one)
  await delay(390)
  assert(probeItems(inspect('dock-minimize'), name)[0].iconic)
  await dock.click(one)
  await delay(390)
  assert(!probeItems(inspect('dock-normal'), name)[0].iconic)
  log('PASS menu target + minimize + reactivate')
  await probeDo(name, 'finish')
  await until(() => writer.exitCode === 0, 'normal fixture exit')
  await dock.wait(one + '[data-count="0"]')
  await dock.click(one)
  await live(name)
  assert.notEqual(probeItems(inspect('dock-launched'), name)[0].pid, writer.pid)
  log('PASS launch a closed pinned EXE')
  await dock.click('[aria-label=设置]')
  await ui.wait('.center')
  await ui.click('[data-section=dock]')
  await ui.shot('dock-preferences')
  await ui.select('[aria-label=隐藏方式]', 'always')
  await dock.wait('.handle')
  await dock.shot('collapsed')
  const box = await dock.box('.handle')
  await dock.mouse('mouseMoved', box, 'none')
  await dock.wait('.dockbar')
  await ui.select('[aria-label=隐藏方式]', 'never')
  await delay(580)
  assert(await dock.has('.dockbar'))
  await ui.click('[aria-label="启用 Dock"]')
  await delay(380)
  assert(!dockWin(inspect('disabled')).visible)
  await ui.click('[aria-label="启用 Dock"]')
  await dock.wait('.dockbar')
  await ui.click('.pins .pin-row button[title=取消固定]')
  assert.deepEqual(inspect('unpin').pins, [name])
  await ui.click('[aria-label=关闭]')
  log('PASS collapse, expand, disable, reload and unpin')
  await probeDo(name, 'full')
  await delay(500)
  const full = inspect('foreground-fullscreen')
  assert(probeItems(full, name)[0].active)
  assert(!dockWin(full).visible)
  assert(!full.windows.some((w) => w.name === 'Aether Stage' && w.visible))
  await probeDo(name, 'full')
  await dock.wait('.dockbar')
  log('PASS surrender full-screen and return')
  await dock.click('.aether')
  await ui.wait('#search')
  for (const [q, expect] of [
    ['jsq', '计算器'],
    ['jisuanqi', '计算器'],
    ['ｃａｌｃ', '计算器'],
    ['计算器', '计算器'],
    ['display', '显示设置'],
    ['（２４＋６）×３', '90'],
    ['(24+6)*3', '90'],
    ['1/0', ''],
    ['WriterProbe', 'WriterProbe'],
  ]) {
    await ui.field('#search', q)
    await delay(90)
    const label = await ui.dom("document.querySelector('.result .grow')?.textContent||''")
    if (expect) assert.equal(label, expect)
    else assert(!(await ui.has('.result .cmd-icon .lucide-calculator')))
    if (q === 'jsq') await ui.shot('pinyin')
    if (q === '(24+6)*3') await ui.shot('calculator')
  }
  log('PASS local + aliases + pinyin + calculator')
  await ui.key('Escape', 'Escape', 27)
  await restoreClean()
  await probeDo(name, 'finish')
  await dock.wait(one + '[data-count="0"]')
  await dock.click('.aether')
  await ui.wait('#search')
  await ui.field('#search', name)
  const launchPath = await ui.dom("document.querySelector('.result')?.title")
  assert.equal(launchPath, join(root, name + '.exe'))
  await ui.key('Enter', 'Enter', 13)
  await live(name)
  await restoreClean()
  await dock.click('.aether')
  await ui.wait('.result')
  assert.equal(await ui.dom("document.querySelector('.result')?.title"), launchPath)
  assert.equal(inspect('history').usage, 1)
  await ui.shot('launcher')
  log('PASS Enter launches exactly the local test target; most recent updates')
}
async function nativeStage() {
  const initial = await startGroups()
  // Alternate two native thumbnail cards. No webview command selects the group.
  const rounds = suite === 'stress' ? 40 : 14
  for (let i = 0; i < rounds; i++) {
    nativeCheck('card', 0)
    await delay(410)
    const data = inspect('native-card-' + i)
    assert.equal(data.running, 1, 'test instance exited during stress')
    assert.equal(data.stage.length, 4, 'stage ended during stress')
    assert.equal(data.metrics.stage_unconfirmed, 0)
    assert(probeItems(data).every((w) => w.iconic === (i % 2 === 0)))
    assert.equal(probeItems(data, 'WriterProbe')[0].iconic, i % 2 !== 0)
    assert(probeItems(data, 'LabProbe')[0].iconic)
  }
  log('PASS', rounds, 'alternating native DWM cards, HWND state after each switch')
  nativeCheck('drag', 1)
  await delay(540)
  const combined = inspect('native-drag')
  assert.equal(combined.metrics.stage_unconfirmed, 0)
  assert(!probeItems(combined, 'LabProbe')[0].iconic)
  assert(probeItems(combined).every((w) => !w.iconic))
  log('PASS drag on native card adds to front')
  await stagePage()
  await ui.shot('stage-drag')
  await ui.button('暂停增强')
  await delay(700)
  const paused = inspect('stage-paused')
  assert.deepEqual(originalMap(paused), originalMap(initial))
  assert.equal(paused.stage.length, 0)
  assert(!paused.windows.some((w) => w.name === 'Aether Stage' && w.visible))
  await ui.button('恢复增强')
  await delay(500)
  log('PASS pause restores stage originals and hides cards')
}
async function stageRecovery() {
  const initial = await startGroups()
  // Only the executable launched in this fresh scratch directory is interrupted.
  assert.equal(
    inspect('before-abnormal-exit').windows.find((w) => w.name === 'Aether Desktop').pid,
    app.pid,
  )
  app.kill()
  await until(() => app.signalCode || app.exitCode !== null, 'interrupt')
  for (const socket of sockets) socket.sock.close()
  sockets = []
  ui = dock = app = null
  await delay(900)
  const crash = inspect('stage-crashed')
  assert.equal(crash.running, 1)
  assert.equal(crash.stage.length, 4)
  await start()
  await ui.wait('.notice')
  await ui.shot('recovery')
  const locked = inspect('recovery-paused')
  assert.equal(locked.metrics.registered_launcher, 0)
  assert.deepEqual(originalMap(locked), originalMap(crash))
  await ui.button('恢复增强')
  await stagePage()
  await ui.button('还原原布局')
  await delay(810)
  const back = inspect('stage-recovered')
  assert.deepEqual(originalMap(back), originalMap(initial))
  assert.equal(back.stage.length, 0)
  log('PASS crash recovery requires consent and restores exact identities')
}
async function enrollmentAndExit() {
  const original = await startGroups()
  fixture('SlowProbe')
  const later = await live('SlowProbe')
  assert.equal(later.stage.length, 4)
  const extra = probeItems(later, 'SlowProbe')[0]
  assert(!extra.iconic)
  await stagePage()
  await ui.button('添加窗口')
  await ui.wait('.dialog[aria-label="添加调度窗口"]')
  await ui.click('[aria-label=添加为独立组]')
  await ui.click('.dialog .window-item[title=' + JSON.stringify(join(root, 'SlowProbe.exe')) + ']')
  await delay(520)
  const now = inspect('enrolled-later')
  assert.equal(now.stage.length, 5)
  assert(probeItems(now, 'SlowProbe')[0].iconic)
  log('PASS additional selected window becomes a separate group')
  await ui.click('[aria-label=完全退出]')
  await ui.wait('[role=alertdialog]')
  await ui.click('[role=alertdialog] .primary')
  await until(() => app.exitCode === 0, 'normal exit')
  await delay(350)
  const end = inspect('exit-restores')
  const previous = originalMap(original)
  previous.push([extra.hwnd, extra.pid, extra.rect, extra.zoom, extra.iconic])
  assert.deepEqual(
    originalMap(end),
    previous.sort((a, b) => a[0] - b[0]),
  )
  assert.equal(end.stage.length, 0)
  assert.equal(end.running, 0)
  log('PASS exit restores five original windows including the late arrival')
}
async function ambiguousSuite() {
  fixture('LayoutProbe')
  await live('LayoutProbe', 2)
  await spaces()
  await capture('阅读与标注', 'LayoutProbe', true, '0')
  await probeDo('LayoutProbe', 'finish')
  await until(async () => !(await dock.has('.task[aria-label=LayoutProbe]')), 'original probes finished')
  fixture('LayoutProbe')
  await live('LayoutProbe', 2)
  await probeDo('LayoutProbe', 'retitle')
  await probeDo('LayoutProbe', 'retitle', 2)
  await probeDo('LayoutProbe', 'move')
  await probeDo('LayoutProbe', 'move', 2)
  const initial = inspect('two-ambiguous')
  await ui.click('.space-tile .btn')
  await ui.wait('.resolve-rows')
  const options = await ui.dom(
    'Array.from(document.querySelectorAll(".resolve-rows select"),s=>[s.value,...Array.from(s.options,o=>o.value)])',
  )
  assert.equal(options.length, 2)
  assert(options.every((v) => v[0] === 'skip' && v.length === 4))
  assert.deepEqual(rectangles(initial), rectangles(inspect('unresolved')))
  await ui.select('.resolve-row select', options[0][2])
  await ui.select('.resolve-row select', options[0][2], 1)
  assert(await ui.dom('document.querySelector(".pageContent .btn.primary").disabled'))
  await ui.shot('ambiguous-choice')
  await ui.select('.resolve-row select', options[0][3], 1)
  await ui.button('确认恢复')
  await restoreClean()
  const assigned = inspect('confirmed-distinct')
  assert.equal(assigned.metrics.verified_windows, 2)
  const targets = assigned.layouts[0].items
  for (let i = 0; i < 2; i++) {
    const selected = Number(options[0][2 + i])
    assert.deepEqual(assigned.windows.find((w) => w.hwnd === selected).rect, targets[i].slice(2, 6))
  }
  await spaces()
  await ui.button('上一次布局')
  await restoreClean()
  assert.deepEqual(rectangles(inspect('undo-distinct')), rectangles(initial))
  log('PASS two ambiguous titles, duplicate rejection, unique assignments and undo')
  await spaces()
  fixture('WriterProbe')
  await live('WriterProbe')
  await ui.click('[aria-label=编辑布局]')
  await ui.click('[aria-label=添加现有窗口]')
  const sel = '.dialog .window-item'
  const index = await ui.dom(
    'Array.from(document.querySelectorAll("' +
      sel +
      '")).findIndex(el=>el.textContent.includes("WriterProbe"))',
  )
  assert(index >= 0)
  const verified = await ui.dom(
    'window.__TAURI_INTERNALS__.invoke("list_windows").then(ws=>ws.filter(w=>w.app.name==="WriterProbe").map(w=>w.app.path))',
  )
  assert.deepEqual(verified, [join(root, 'WriterProbe.exe')])
  await ui.click(sel, index)
  await ui.button('平铺')
  await ui.shot('editor-grid')
  await ui.button('保存更改')
  const grid = inspect('three-tiled')
  assert.equal(grid.layouts[0].items.length, 3)
  await ui.click('[aria-label=编辑布局]')
  await ui.click('.studio-scroll button', 2)
  await ui.click('[title=从布局移除]')
  await ui.button('保存更改')
  const removed = inspect('remove-slot')
  assert.equal(removed.layouts[0].items.length, 2)
  assert.deepEqual(rectangles(removed, 'WriterProbe'), rectangles(grid, 'WriterProbe'))
  log('PASS live addition, 3-window tiling, remove without operating real windows')
}
async function prefsSuite() {
  await ui.click('.theme.light')
  await delay(300)
  await ui.shot('light')
  await ui.click('.theme.dark')
  await ui.shot('dark')
  await ui.click('[data-section=performance]')
  await ui.shot('performance')
  for (const [name, field] of [
    ['超级启动器', 'registered_launcher'],
    ['工作空间', 'registered_switch'],
  ]) {
    await ui.click('[role=switch][aria-label="' + name + '"]')
    await delay(230)
    assert.equal(inspect('off-' + field).metrics[field], 0)
    await ui.click('[role=switch][aria-label="' + name + '"]')
    await delay(300)
    assert.equal(inspect('on-' + field).metrics[field], 1)
  }
  await ui.click('[aria-label=节能模式]')
  assert.equal(inspect('eco').settings.eco, true)
  await ui.click('[aria-label=节能模式]')
  await ui.button('更新索引')
  await delay(1200)
  await ui.click('[data-section=dock]')
  for (const [label, field, expected] of [
    ['图标大小', 'size', 28],
    ['底部间距', 'margin', 0],
    ['背景不透明度', 'opacity', 20],
    ['水平偏移', 'offset', -100],
  ]) {
    const sel = 'input[aria-label="' + label + '"]'
    await ui.click(sel)
    await ui.key('Home', 'Home', 36)
    await delay(250)
    assert.equal(inspect('slider-' + field).settings[field], expected)
  }
  await ui.click('[data-section=stage]')
  await ui.click('[aria-label=启用台前调度]')
  await delay(300)
  assert.equal(inspect('disabled-stage').settings.stage, false)
  await finish()
  await start()
  await ui.wait('.center')
  const restarted = inspect('prefs-restarted')
  assert.equal(restarted.settings.stage, false)
  assert.equal(restarted.settings.theme, 'dark')
  assert.equal(restarted.settings.size, 28)
  assert(!restarted.windows.some((w) => w.visible && w.name === 'Aether Stage'))
  log('PASS module rebinds, index, eco, four sliders, theme and stage preference after restart')
}
async function collisions() {
  // Reserve only an unused direct key on this thread, never invoke someone else's.
  const locker = spawn(
    'py',
    ['-X', 'utf8', join(here, 'check_native.py'), root, String(app.pid), 'occupied'],
    { windowsHide: true, stdio: ['pipe', 'pipe', 'pipe'] },
  )
  try {
    await new Promise((ok, fail) => {
      locker.stdout.once('data', (v) =>
        v.toString().includes('reserved') ? ok() : fail(Error('key not held')),
      )
      locker.once('exit', () => fail(Error('could not reserve unused Ctrl+Alt+8')))
    })
    fixture('LayoutProbe')
    await live('LayoutProbe', 2)
    await spaces()
    await capture('冲突测试', 'LayoutProbe', true, '8')
    await delay(310)
    assert.equal(inspect('system-conflict').metrics.registered_direct, 0)
    assert((await ui.dom('document.querySelector(".space-tile").innerText')).includes('快捷键未生效'))
    await ui.click('[data-section=keys]')
    assert((await ui.dom('document.querySelector(".notice").textContent')).includes('已被占用'))
    await ui.shot('collision')
  } finally {
    locker.stdin.end('\n')
  }
  await until(() => locker.exitCode === 0, 'release key')
  await ui.button('暂停增强')
  await delay(230)
  await ui.button('恢复增强')
  await delay(240)
  assert.equal(inspect('direct-rebound').metrics.registered_direct, 1)
  await ui.click('[title="解除绑定 · 冲突测试"]')
  await delay(280)
  assert.equal(inspect('unbound').metrics.registered_direct, 0)
  log('PASS OS conflict visible, rebind when freed, unbind releases key')
}
async function gpuRestart() {
  await ui.click('[data-section=performance]')
  await ui.click('[aria-label=硬件加速]')
  assert.equal(inspect('gpu-on').settings.hardware, true)
  await finish()
  await start(['--settings'], true)
  await ui.wait('.center')
  await ui.click('[data-section=performance]')
  await ui.shot('hardware')
  assert((await ui.dom('document.querySelector(".pageContent").innerText')).includes('GPU 渲染'))
  await dock.click('.aether')
  await ui.wait('#search')
  await ui.field('#search', 'jsq')
  assert.equal(await ui.dom('document.querySelector(".result .grow")?.textContent'), '计算器')
  log('PASS restart with accelerated rendering and local search')
}
async function stageLifecycle() {
  const initial = await startGroups()
  if (!inspect('focus-check').windows.some((w) => w.active && w.name === 'Aether Desktop')) {
    // A synthetic WebView click alone cannot transfer foreground permission.
    nativeCheck('panel')
    await ui.wait('.surface.spaces')
    await delay(220)
    assert(inspect('selector-active').windows.some((w) => w.active && w.name === 'Aether Desktop'))
  }
  await dock.click('.task[aria-label="WriterProbe"]')
  await delay(850)
  const viaDock = inspect('stage-via-dock')
  assert(probeItems(viaDock).every((w) => w.iconic))
  assert(probeItems(viaDock, 'WriterProbe')[0].active)
  log('PASS switching a minimized group from Dock')
  await probeDo('WriterProbe', 'finish')
  await delay(640)
  const alive = inspect('stage-active-closed')
  assert(alive.windows.filter((w) => w.name.endsWith('Probe') && !w.iconic).length >= 1)
  fixture('WriterProbe')
  const replaced = await live('WriterProbe')
  const replacement = probeItems(replaced, 'WriterProbe')[0]
  assert.notEqual(replacement.pid, probeItems(initial, 'WriterProbe')[0].pid)
  await probeDo('WriterProbe', 'move')
  const moved = inspect('replacement-independent')
  await stagePage()
  await ui.button('结束并还原')
  await ui.wait('.stage-picker')
  const end = inspect('after-close-and-undo')
  assert.deepEqual(rectangles(end, 'WriterProbe'), rectangles(moved, 'WriterProbe'))
  assert.deepEqual(rectangles(end, 'LayoutProbe'), rectangles(initial, 'LayoutProbe'))
  assert.deepEqual(rectangles(end, 'LabProbe'), rectangles(initial, 'LabProbe'))
  log('PASS closing active member, recovery and no replacement moved')
}
async function compactSuite() {
  fixture('LayoutProbe')
  await live('LayoutProbe', 2)
  await spaces()
  await capture('尺寸回归', 'LayoutProbe', true, '0')
  await ui.click('[aria-label=编辑布局]')
  await ui.wait('.studio')
  const values = []
  for (const [width, height] of [
    [812, 572],
    [720, 540],
    [612, 478],
    [480, 390],
  ]) {
    await ui.cmd('Emulation.setDeviceMetricsOverride', {
      width,
      height,
      deviceScaleFactor: 1.25,
      mobile: false,
    })
    await delay(300)
    const details = await ui.dom(
      '(' +
        (() => {
          const pane = document.querySelector('.pageContent')
          const controls = [...pane.querySelectorAll('button,input,select')]
          const wide = controls
            .filter((el) => el.getBoundingClientRect().right > innerWidth + 1)
            .map((el) => el.title || el.getAttribute('aria-label') || el.textContent)
          return { viewport: innerWidth, overflow: pane.scrollWidth - pane.clientWidth, wide }
        }) +
        ')()',
    )
    values.push(details)
    if (width === 612) await ui.shot('compact-editor')
  }
  await ui.cmd('Emulation.clearDeviceMetricsOverride')
  log('emulated widths', JSON.stringify(values))
  assert(values.every((v) => v.overflow <= 1 && v.wide.length === 0))
  await ui.field('[aria-label=窗口宽度]', 820)
  await ui.key('s', 'KeyS', 83, 2)
  await ui.wait('.space-grid')
  assert.equal(inspect('keyboard-save').layouts[0].items[0][4], 820)
  log('PASS width checks and Ctrl+S while a numeric field is focused')
}
async function run() {
  if (suite === 'files' || suite === 'file-cache') {
    const fixture = join(root, 'data', 'SearchFixtures')
    for (const sub of ['课程', '归档']) {
      mkdirSync(join(fixture, sub), { recursive: true })
      writeFileSync(join(fixture, sub, '高等数学期末报告.pdf'), 'QA-test-contents')
    }
    writeFileSync(join(fixture, '课程', '高等数学课堂笔记.docx'), 'QA-test-contents')
    writeFileSync(join(fixture, '待办事项.txt'), 'QA-test-contents')
    writeFileSync(join(fixture, 'Hello World.txt'), 'QA-test-contents')
    writeFileSync(join(fixture, 'script.cmd'), '')
  }
  if (suite === 'auto-quality' || suite === 'auto-sync') {
    const dir = process.env.AETHER_TEST_WPE
    assert(dir)
    execFileSync('py', ['-X', 'utf8', join(here, 'seed_quality.py'), root, dir], { windowsHide: true })
    if (suite === 'auto-sync') {
      const file = join(dir, 'projects', 'defaultprojects', 'shimmering_particles', 'scene.json')
      const profile = {
        general: { wallpaperconfig: { selectedwallpapers: { Monitor0: { file } } } },
        wproperties: {
          [file]: {
            Monitor0: { style: '1', count: 1.6, backgroundcolor: '1 0 0' },
            Monitor1: { count: 0.1 },
          },
        },
      }
      writeFileSync(
        join(root, 'data', 'test-wall-config.json'),
        JSON.stringify({ [process.env.USERNAME]: profile }),
      )
      execFileSync('py', ['-X', 'utf8', join(here, 'seed_override.py'), root, dir], {
        windowsHide: true,
      })
    }
  }
  if (
    suite.startsWith('auto') &&
    !['auto-workspace', 'auto-empty', 'auto-strip', 'auto-quality', 'auto-sync'].includes(suite)
  ) {
    for (const name of suite === 'auto-reentry'
      ? ['WriterProbe', 'LabProbe']
      : ['LabProbe', 'WriterProbe', 'LayoutProbe']) {
      fixture(name)
      await delay(390)
    }
  }
  await start()
  await ui.wait('.center')
  if (suite === 'auto-quality' || suite === 'auto-sync') {
    const before = inspect('upgrade')
    assert.equal(before.stage.length, 0)
    const command = (name, params = {}) =>
      ui.dom(
        'window.__TAURI_INTERNALS__.invoke(' + JSON.stringify(name) + ',' + JSON.stringify(params) + ')',
      )
    const entry = (await command('wall_library'))[0]
    assert(entry.live && entry.kind === 'scene')
    const modal = '.wall-engine-confirm [aria-label=开始播放]'
    await ui.wait(modal)
    assert((await command('wall_info')).upgrade)
    assert(!before.metrics.engine_open && !before.metrics.wall_loaded)
    assert(!before.windows.some((w) => w.name === 'Aether Media'))
    log('PASS legacy selection mapped to an installed project, no preview decoder or unconfirmed launch')
    await ui.click('.wall-engine-confirm .btn')
    await ui.wait('.wall-card[data-kind=scene]')
    if (suite === 'auto-sync') {
      assert(entry.current)
      await ui.click('.wall-follow')
    } else await ui.click('.wall-card[data-kind=scene]')
    await ui.wait(modal)
    await ui.click(modal)
    await delay(1200)
    const state = inspect('native-project')
    const m = state.metrics
    const [width, height] = state.windows
      .find((w) => w.name === 'Aether Canvas' && w.visible)
      .rect.slice(2)
    log(
      'raw dimensions',
      JSON.stringify({
        width,
        height,
        client: [m.engine_width, m.engine_height],
        crop: [m.wall_crop_width, m.wall_crop_height],
      }),
    )
    assert.equal(m.engine_open, 1)
    assert.equal(m.wall_1to1, 1)
    assert.equal(m.wall_layers, 2)
    assert.deepEqual(
      [m.engine_width, m.engine_height, m.wall_crop_width, m.wall_crop_height],
      [width, height, width, height],
    )
    const info = await command('wall_info')
    assert(info.kind === 'engine' && !info.upgrade && !info.paused && !info.issue)
    let blocked = false
    try {
      await command('wall_choose', { id: entry.id })
    } catch {
      blocked = true
    }
    assert(blocked, 'thumbnail was allowed as desktop')
    const tune = async () => {
      await ui.click('.wall-current [aria-label=壁纸参数]')
      await ui.wait('.tune-row[data-param=style]')
    }
    const sample = (tag) => {
      const v = JSON.parse(
        execFileSync('py', ['-X', 'utf8', join(here, 'tune_readback.py'), root, String(app.pid)], {
          windowsHide: true,
          encoding: 'utf8',
        }),
      )
      log('edge', tag, JSON.stringify(v))
      return v
    }
    if (suite === 'auto-sync') {
      const red = sample('from config')
      await tune()
      const panel = await command('wall_parameters')
      assert.equal(panel.state, 'matched')
      assert.equal(panel.synced, 3)
      assert.deepEqual(panel.values, {})
      assert(red.median[0] > red.median[2] + 25)
      assert.equal(panel.fields.find((f) => f.key === 'count').initial, 1.6)
      assert(!(await ui.has('.wall-tuner header .btn')))
      const config = join(root, 'data', 'test-wall-config.json')
      const doc = JSON.parse(readFileSync(config, 'utf8'))
      const target = Object.values(doc[process.env.USERNAME].wproperties)[0]
      target.Monitor0.backgroundcolor = '0 0 1'
      writeFileSync(config, JSON.stringify(doc))
      await until(
        () => ui.dom('document.querySelector("[data-param=backgroundcolor] input")?.value==="#0000ff"'),
        'saved color update',
        6500,
      )
      await delay(480)
      const blue = sample('changed config')
      assert(blue.median[2] > blue.median[0] + 25 && blue.born === red.born)
      const shot = await ui.cmd('Page.captureScreenshot', {
        format: 'png',
        clip: await ui.dom(
          '(()=>{const {x,y,width,height}=document.querySelector(".wall-tuner").getBoundingClientRect();return{x,y,width,height,scale:1}})()',
        ),
        fromSurface: true,
      })
      writeFileSync(join(root, 'sync.png'), Buffer.from(shot.data, 'base64'))
      await command('wall_choose', { id: 'builtin' })
      await delay(650)
      assert.equal(inspect('released').metrics.engine_closed, 1)
      log(
        'PASS upstream settings, no local override, file change replay, one dedicated window withdrawn',
      )
      return
    }
    const input = async (selector, value) => {
      assert(
        await ui.dom(
          '(' +
            ((sel, next) => {
              const el = document.querySelector(sel)
              if (!el) return false
              Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(el, next)
              el.dispatchEvent(new Event('input', { bubbles: true }))
              el.dispatchEvent(new Event('change', { bubbles: true }))
              return true
            }) +
            ')(' +
            JSON.stringify(selector) +
            ',' +
            JSON.stringify(value) +
            ')',
        ),
      )
      await delay(450)
    }
    await tune()
    assert(!(await ui.has('[data-param=backgroundcolor]')))
    await ui.select('[data-param=style] select', '1')
    await ui.wait('[data-param=backgroundcolor]')
    await input('[data-param=count] input[type=range]', '1.6')
    const color = '[data-param=backgroundcolor] input[type=color]'
    await input(color, '#ff0000')
    const red = sample('red')
    await input(color, '#0000ff')
    const blue = sample('blue')
    const settings = await command('wall_parameters')
    log('values', JSON.stringify(settings.values))
    assert.equal(settings.values.count, 1.6)
    assert.equal(settings.values.backgroundcolor, '0 0 1')
    assert.equal(settings.values.style, '1')
    const rect = await ui.dom(
      '(()=>{const {x,y,width,height}=document.querySelector(".wall-tuner").getBoundingClientRect();return{x,y,width,height,scale:1}})()',
    )
    const shot = await ui.cmd('Page.captureScreenshot', { format: 'png', clip: rect, fromSurface: true })
    writeFileSync(join(root, 'parameters.png'), Buffer.from(shot.data, 'base64'))
    assert(
      red.median[0] > red.median[2] + 25 && blue.median[2] > blue.median[0] + 25,
      'renderer did not change from red to blue',
    )
    assert.equal(red.born, blue.born)
    let refused = false
    try {
      await command('wall_adjust', { id: settings.id, patch: { count: 99 }, reset: false })
    } catch {
      refused = true
    }
    assert(refused)
    await ui.button('完成')
    await ui.button('暂停播放')
    await delay(380)
    await ui.button('恢复播放')
    await ui.click(modal)
    await delay(1080)
    const restored = sample('replay')
    assert(restored.median[2] > restored.median[0] + 25)
    await tune()
    log('checking count reset')
    await ui.click('[data-param=count] .tune-clear')
    await delay(380)
    assert(!('count' in (await command('wall_parameters')).values))
    log('PASS single reset')
    await ui.button('全部重置')
    log('checking all resets')
    await ui.button('确认重置')
    await delay(480)
    assert.deepEqual((await command('wall_parameters')).values, {})
    log(
      'PASS conditional combo, slider, real color change, replay after pause, reject invalid range, per-field and full reset',
    )
    await command('wall_choose', { id: 'builtin' })
    await delay(560)
    assert.equal(inspect('released').metrics.engine_closed, 1)
    log('PASS full-size client and crop, blocked thumbnail, named window released')
    return
  }
  if (suite === 'file-cache') {
    const call = (cmd, p = {}) =>
      ui.dom('window.__TAURI_INTERNALS__.invoke(' + JSON.stringify(cmd) + ',' + JSON.stringify(p) + ')')
    const status = () => call('file_status')
    const search = (query) => call('search', { query, filesOnly: true })
    const cache = join(root, 'data', 'file-names-v1.idx')
    const initial = await until(async () => {
      const s = await status()
      return !s.scanning && s.cache_bytes > 0 && s
    }, 'initial disk index')
    assert(!initial.reused && initial.count === 8 && existsSync(cache))
    log('PASS initial disk index', initial.count, initial.cache_bytes)
    await finish()
    const { renameSync, unlinkSync } = await import('node:fs')
    const sub = join(root, 'data', 'SearchFixtures', '课程')
    renameSync(join(sub, '高等数学期末报告.pdf'), join(sub, '离线改名.pdf'))
    unlinkSync(join(sub, '高等数学课堂笔记.docx'))
    writeFileSync(join(sub, '新建测试.txt'), 'isolated')
    await start()
    await ui.wait('.center')
    const second = await until(async () => {
      const s = await status()
      return !s.scanning && s.reused && s
    }, 'index reuse')
    assert.equal(second.count, 8)
    assert.equal((await search('高等数学')).length, 1)
    assert.equal((await search('离线改名')).length, 1)
    assert.equal((await search('新建测试')).length, 1)
    log(
      'PASS reuse with offline rename, delete and addition',
      JSON.stringify({ fallback: second.fallback, repaired: second.repaired }),
    )
    await ui.click('[data-section=performance]')
    await ui.wait('.scan-cache')
    await ui.dom("document.querySelector('.scan-cache').scrollIntoView({block:'center'})")
    await ui.shot('saved-index')
    writeFileSync(join(sub, '在线更新.txt'), 'isolated')
    await until(async () => (await search('在线更新')).length === 1, 'live update after restore')
    await ui.click('[aria-label=搜索文件与文件夹]')
    await until(async () => !existsSync(cache) && (await status()).options.disabled, 'cache cleared')
    log('PASS live update and disable clears saved index')
    return
  }
  if (suite === 'files') {
    const { testFiles } = await import('./files.mjs')
    return testFiles({ ui, root, inspect, until, log, delay })
  }
  if (suite === 'auto-strip') {
    const state = inspect('no-apps')
    assert.equal(state.stage.length, 0)
    await ui.click('[aria-label=返回桌面]')
    await restoreClean()
    await delay(480)
    const empty = inspect('without-group')
    assert(empty.windows.some((w) => w.name === 'Aether Canvas' && w.visible && !w.iconic))
    assert.equal(empty.metrics.header_composite, 1)
    const sample = execFileSync('py', ['-X', 'utf8', join(here, 'header_readback.py'), root, 'empty'], {
      encoding: 'utf8',
      windowsHide: true,
    })
    log('PASS transparent empty desktop', sample.trim())
    await ui.wait('.staging')
    log('PASS native header opens staging')
    return
  }
  if (suite === 'auto-reentry') {
    const { reentry } = await import('./reentry.mjs')
    return reentry({
      ui: () => ui,
      dock: () => dock,
      root,
      inspect,
      until,
      delay,
      log,
      probeDo,
      finish,
      start,
      stagePage,
      nativeCheck,
      restoreClean,
    })
  }
  if (suite === 'auto-engine') {
    const { engineTest } = await import('./engine_test.mjs')
    return engineTest({
      root,
      ui,
      app,
      stagePage,
      restoreClean,
      inspect,
      log,
      until,
      delay,
      nativeCheck,
      finish,
    })
  }
  if (['auto-many', 'auto-media'].includes(suite)) {
    const { extras } = await import('./extras.mjs')
    const ffmpeg =
      process.env.AETHER_TEST_FFMPEG ||
      join(dirname(root), 'video-tools', 'imageio_ffmpeg', 'binaries', 'ffmpeg-win-x86_64-v9.0.2.exe')
    await extras({
      suite,
      root,
      ui,
      app,
      probes,
      fixture,
      inspect,
      log,
      stagePage,
      restoreClean,
      slotRects,
      until,
      delay,
      captureMedia,
      wallSurface,
      ffmpeg,
      nativeCheck,
    })
    if (suite === 'auto-media') {
      const call = (command, args = {}) =>
        ui.dom(
          'window.__TAURI_INTERNALS__.invoke(' +
            JSON.stringify(command) +
            ',' +
            JSON.stringify(args) +
            ')',
        )
      const movie = (await call('wall_library')).find((v) => v.title === 'QA-Engine')
      assert(movie)
      await call('wall_choose', { id: movie.id })
      await delay(580)
      await call('wall_pause', { paused: true })
      await delay(460)
      await finish()
      await start()
      await ui.wait('.center')
      const saved = await call('wall_info')
      assert(saved.paused && saved.name === 'QA-Engine' && !saved.issue)
      await captureMedia('video-paused-restart')
      await call('wall_pause', { paused: false })
      const cfg = (await call('snapshot')).profile.settings
      await call('preferences', { settings: { ...cfg, eco: true } })
      await delay(510)
      await captureMedia('video-paused-eco')
      await call('preferences', { settings: { ...cfg, eco: false } })
      await delay(500)
      await ui.click('[aria-label=关闭]')
      await restoreClean()
      await captureMedia('video-restart')
      nativeCheck('card', 0)
      await delay(620)
      const result = inspect('media-flight')
      assert.equal(result.metrics.flight_media, 1)
      assert.equal(result.metrics.wall_layers, 2)
      assert.equal(result.metrics.flight_finished, 1)
      log('PASS renderer on restart, eco pauses, playback resumes and media flight')
    }
    return
  }
  if (suite === 'native' || suite === 'stress') return nativeStage()
  if (suite.startsWith('auto')) return automaticSuite()
  if (suite === 'hover') return hoverSuite()
  if (suite === 'hidden') return hiddenSuite()
  if (suite === 'recovery') return stageRecovery()
  if (suite === 'demo') {
    fixture('BackdropProbe')
    await delay(450)
    await startGroups()
    // The non-activating curtain may be behind unrelated windows. Raise
    // only our own forms, then re-check occlusions before any screenshot.
    await probeDo('BackdropProbe', 'front')
    await probeDo('LayoutProbe', 'front', 2)
    await probeDo('LayoutProbe', 'front')
    inspect('demo-pair')
    nativeCheck('card', 0)
    await delay(650)
    await probeDo('WriterProbe', 'front')
    inspect('demo-solo')
    log(
      'demo captures',
      existsSync(join(root, 'demo-pair.png')),
      existsSync(join(root, 'demo-solo.png')),
    )
    await probeDo('BackdropProbe', 'finish')
    await stagePage()
    await ui.button('结束并还原')
    await ui.wait('.stage-picker')
    return
  }
  if (suite === 'enroll') return enrollmentAndExit()
  if (suite === 'prefs') return prefsSuite()
  if (suite === 'ambiguous') return ambiguousSuite()
  if (suite === 'conflict') return collisions()
  if (suite === 'gpu') return gpuRestart()
  if (suite === 'lifecycle') return stageLifecycle()
  if (suite === 'compact') return compactSuite()
  if (suite === 'stage') return stageSuite()
  if (suite === 'dock') return dockSuite()
  if (suite === 'launch') return launchSuite()
  if (suite === 'layout') return layout()
  await ui.shot('settings')
  await dock.shot('dock')
  log(
    'ready',
    await ui.dom('[innerWidth,innerHeight,devicePixelRatio].join("/")'),
    await dock.dom('document.querySelectorAll(".task").length'),
  )
}
log('exe', digest, 'suite', suite)
try {
  await run()
  log('PASS controls')
} catch (e) {
  log('FAIL', String(e).slice(0, 250), e.stack?.match(/(?:release|extras).mjs:\d+:\d+/)?.[0] || '')
  if (
    !['auto-engine', 'auto-quality', 'auto-sync'].includes(suite) &&
    ui &&
    (await ui.has('.studio,.launcher,.space-grid,.resolve-rows,.menu,.stage-groups').catch(() => false))
  )
    await ui.shot('failure').catch(() => {})
  if (dock && !['auto-engine', 'auto-quality', 'auto-sync'].includes(suite))
    await dock.shot('failure-dock').catch(() => {})
  process.exitCode = 1
} finally {
  for (const name of probes)
    if (existsSync(join(root, name + '.exe.events.csv'))) await probeDo(name, 'finish')
  await finish()
  log('PASS orderly exit')
}

async function hoverSuite() {
  const original = await startGroups()
  nativeCheck('hover')
  const hover = JSON.parse(readFileSync(join(root, 'hover.json'), 'utf8'))
  log('PASS left preview width', hover.before[2], hover.after[2], hover.end[2])
  const b = await dock.box('.task[aria-label=WriterProbe]')
  assert(b?.hit)
  const widths = () =>
    dock.dom(
      'Array.from(document.querySelectorAll(".task .iconwrap"),e=>Math.round(e.getBoundingClientRect().width*100)/100)',
    )
  const i = await dock.dom(
    'Array.from(document.querySelectorAll(".task")).findIndex(n=>n.ariaLabel==="WriterProbe")',
  )
  assert(i > 0)
  const idle = { x: 1, y: 5 }
  await dock.mouse('mouseMoved', idle, 'none')
  await dock.shot('dock-normal')
  const before = await widths()
  await dock.mouse('mouseMoved', b, 'none')
  await dock.shot('dock-hover')
  const after = await widths()
  await dock.mouse('mouseMoved', idle, 'none')
  await delay(290)
  const end = await widths()
  log('Dock measured CSS widths', JSON.stringify({ i, before, after, end }))
  assert(after[i] > before[i] * 1.17 && after[i - 1] > before[i - 1] * 1.05 && after[i] > after[i - 1])
  assert.deepEqual(end, before)
  assert.equal(inspect('hover').metrics.stage_unconfirmed, 0)
  await stagePage()
  await ui.button('结束并还原')
  await ui.wait('.stage-picker')
  assert.deepEqual(originalMap(inspect('hover-ended')), originalMap(original))
  log('PASS center magnified with neighbors, pointer leaves, original geometry restored')
}
async function hiddenSuite() {
  const initial = await startGroups()
  await probeDo('LayoutProbe', 'hide', 2)
  const hidden = probeItems(inspect('temporarily-hidden')).find((w) => !w.visible)
  assert(hidden)
  await stagePage()
  await ui.button('结束并还原')
  await delay(560)
  const partial = inspect('retry-needed')
  assert.equal(partial.stage.length, 1)
  assert.equal(partial.stage[0][1], hidden.hwnd)
  assert.equal(partial.metrics.stage_restored, 3)
  await ui.shot('retry-stage')
  await probeDo('LayoutProbe', 'show', 2)
  await ui.button('还原原布局')
  await ui.wait('.stage-picker')
  const done = inspect('retry-success')
  assert.equal(done.stage.length, 0)
  assert.deepEqual(originalMap(done), originalMap(initial))
  log('PASS hidden HWND retained while 3 restored, then only that HWND restored on retry')
  await spaces()
  await capture('文档身份', 'WriterProbe', false, '0')
  await probeDo('WriterProbe', 'finish')
  await delay(230)
  fixture('WriterProbe')
  await live('WriterProbe')
  await probeDo('WriterProbe', 'retitle')
  await probeDo('WriterProbe', 'move')
  const before = inspect('new-document')
  await ui.click('.space-tile .btn')
  await ui.wait('.resolve-rows')
  assert.equal(await ui.dom('document.querySelector(".resolve-row select").value'), 'skip')
  assert.deepEqual(
    rectangles(inspect('new-document-not-moved'), 'WriterProbe'),
    rectangles(before, 'WriterProbe'),
  )
  log('PASS only one same-path replacement with changed title remains unselected')
}

async function automaticSuite() {
  const snap = () => ui.dom("window.__TAURI_INTERNALS__.invoke('snapshot')")
  const initial = await snap()
  assert(
    initial.profile.settings.stageAuto &&
      initial.profile.settings.stage &&
      initial.profile.settings.stageWide &&
      initial.profile.settings.stageFlight &&
      initial.profile.settings.stageDesktop,
  )
  const active = (d) =>
    d.windows.filter(
      (w) => w.name.endsWith('Probe') && w.name !== 'BackdropProbe' && w.visible && !w.iconic,
    )
  if (suite === 'auto-empty') {
    await delay(250)
    const empty = inspect('blank')
    assert.equal(empty.stage.length, 0)
    assert(empty.windows.some((w) => w.name === 'Aether Canvas' && w.visible))
    assert(empty.bottomHit.every((n) => n === 'Aether Edge' || n === 'Aether Dock'))
    nativeCheck('canvas-settings')
    await ui.wait('.staging')
    nativeCheck('canvas-workspaces')
    await ui.wait('.live-layout')
    nativeCheck('canvas-double')
    await ui.wait('#search')
    await ui.key('Escape', 'Escape', 27)
    await restoreClean()
    nativeCheck('canvas-pause')
    await delay(480)
    const paused = inspect('paused-via-header')
    assert(
      !paused.windows.some(
        (w) => w.visible && ['Aether Canvas', 'Aether Dock', 'Aether Edge'].includes(w.name),
      ),
    )
    assert(paused.bottomHit.every((n) => n === 'outside'))
    log('PASS empty desktop, context, top bar workspace, double-click launcher, pause and release')
    return
  }
  if (suite === 'auto-workspace') {
    fixture('LayoutProbe')
    await live('LayoutProbe', 2)
    await delay(650)
    await spaces()
    await capture('自动切布局', 'LayoutProbe', true, '0')
    await ui.click('.space-tile .btn')
    await restoreClean()
    const result = inspect('auto-yield')
    assert.equal(result.settings.stageAuto, false)
    assert.equal(result.stage.length, 0)
    assert.equal(result.metrics.verified_windows, 2)
    log('PASS confirmed workspace operation restores and suspends automatic grouping')
    return
  }
  await delay(380)
  const enrolled = inspect('auto-originals')
  assert.equal(enrolled.stage.length, 4)
  assert.equal(initial.stage.groups.length, 3)
  assert.equal((await ui.dom("window.__TAURI_INTERNALS__.invoke('list_windows')")).length, 4)
  await stagePage()
  await ui.wait('.staging[data-mode=auto] .front')
  const members = initial.stage.groups.flatMap((g) => g.windows.map((w) => w.app.name))
  assert(members.every((n) => ['LayoutProbe', 'LabProbe', 'WriterProbe'].includes(n)))
  assert.equal(new Set(active(enrolled).map((w) => w.name)).size, 1)
  log('PASS auto at boot without selection', JSON.stringify(members), 'group', initial.stage.active)
  await ui.shot('auto')
  await ui.click('[aria-label=关闭]')
  await restoreClean()
  if (suite === 'auto-desktop') {
    const a = inspect('desktop-on')
    const visible = (d, n) => d.windows.find((w) => w.name === n && w.visible)
    assert(visible(a, 'Aether Canvas'))
    assert(visible(a, 'Aether Edge'))
    const [x, y, width, height] = visible(a, 'Aether Canvas').rect
    assert(height > a.workArea[3])
    assert(a.bottomHit.every((w) => w === 'Aether Edge' || w === 'Aether Dock'))
    assert(visible(a, 'Aether Dock').rect[1] + visible(a, 'Aether Dock').rect[3] > a.workArea[3])
    log(
      'PASS full Aether desktop',
      JSON.stringify({ width, height, area: a.workArea, bottom: a.bottomHit }),
    )
    await stagePage()
    await ui.click('[aria-label=独立桌面]')
    await delay(550)
    const b = inspect('desktop-off')
    assert(!visible(b, 'Aether Canvas') && !visible(b, 'Aether Edge'))
    assert.deepEqual(b.workArea, a.workArea)
    assert(b.bottomHit.every((v) => v === 'outside'))
    assert(visible(b, 'Aether Dock').rect[1] + visible(b, 'Aether Dock').rect[3] <= b.workArea[3])
    await ui.click('[aria-label=独立桌面]')
    await delay(550)
    await ui.click('[aria-label=关闭]')
    await restoreClean()
    assert(visible(inspect('desktop-again'), 'Aether Canvas'))
    nativeCheck('card', 0)
    await delay(510)
    const w = active(inspect('target-fullscreen'))[0]
    const slot = w.name === 'LayoutProbe' && w.rect[0] > 900 ? 2 : 1
    await probeDo(w.name, 'full', slot)
    await delay(470)
    const fs = inspect('true-fullscreen')
    assert(
      !visible(fs, 'Aether Canvas') &&
        !visible(fs, 'Aether Edge') &&
        !visible(fs, 'Aether Dock') &&
        !visible(fs, 'Aether Stage'),
    )
    await probeDo(w.name, 'full', slot)
    await delay(610)
    const returned = inspect('after-fullscreen')
    assert(visible(returned, 'Aether Canvas') && visible(returned, 'Aether Edge'))
    log('PASS off/on and full-screen yield; Windows workarea unchanged')
  } else if (suite === 'auto-resize') {
    await dock.click('.task[aria-label=WriterProbe]')
    await delay(620)
    const writer = (s) => s.windows.find((w) => w.name === 'WriterProbe' && !w.iconic)
    const cards = (s) => s.windows.filter((w) => w.name === 'Aether Stage' && w.visible)
    const start = inspect('resize-start')
    assert(writer(start))
    const rail = Math.max(...cards(start).map((w) => w.rect[0] + Math.round(w.rect[2] * 1.095)))
    assert(rail > 150 && writer(start).rect[0] > rail)
    await probeDo('WriterProbe', 'left')
    await delay(380)
    const move = inspect('resize-normal')
    assert.equal(writer(move).rect[2], 780)
    assert(writer(move).rect[0] > rail)
    await probeDo('WriterProbe', 'enlarge')
    await delay(430)
    const manual = inspect('resize-manual')
    assert.equal(writer(manual).rect[2], manual.workArea[2] - 55)
    assert.equal(writer(manual).rect[0], manual.workArea[0] + 26)
    assert(cards(manual).every((w) => w.rect[2] < 30))
    await probeDo('WriterProbe', 'left')
    await delay(430)
    const back = inspect('resize-back')
    assert(writer(back).rect[0] > rail && cards(back).length === 2)
    await probeDo('WriterProbe', 'max')
    await delay(390)
    const maximized = inspect('resize-max')
    assert(writer(maximized).zoom && cards(maximized).every((w) => w.rect[2] < 30))
    log(
      'PASS reserved hover boundary',
      rail,
      'normal x',
      writer(move).rect[0],
      'manual width',
      writer(manual).rect[2],
      'returned x',
      writer(back).rect[0],
      'and maximized',
    )
  } else if (suite === 'auto-flight') {
    await delay(390)
    const beforeFlight = inspect('before-flight')
    log('bottom hit', JSON.stringify(beforeFlight.bottomHit))
    nativeCheck('flight')
    await delay(530)
    const landed = inspect('landed')
    assert.equal(landed.metrics.flight_finished, 1)
    assert(!landed.windows.some((w) => w.name === 'Aether Flight'))
    log('PASS live flight, transparent background and host released')
  } else if (suite === 'auto-rapid') {
    nativeCheck('burst')
    await delay(640)
    const d = inspect('after-rapid')
    assert(d.running === 1 && d.stage.length === 4)
    assert.equal(new Set(active(d).map((w) => w.name)).size, 1)
    assert(!d.windows.some((w) => w.name === 'Aether Flight' && w.visible))
    assert.equal(d.metrics.stage_unconfirmed, 0)
    const metrics = readFileSync(join(root, 'data', 'metrics.csv'), 'utf8')
    const cancelled = metrics.split(',flight_cancelled,').length - 1
    assert(cancelled > 0)
    log('PASS burst interrupted flights', cancelled, 'one front group and no stranded overlay')
    await delay(6500)
    await dock.click('.task[aria-label=WriterProbe]')
    await delay(590)
    const next = inspect('after-cold-dock')
    if (active(d)[0].name !== 'WriterProbe') assert.equal(active(next)[0].name, 'WriterProbe')
    await dock.click('.utility[aria-label=设置]')
    await ui.wait('.center')
    log('PASS Dock continues to work with hidden panel, resumed after 6s')
  } else if (suite === 'auto-cycle') {
    for (let i = 0; i < 40; i++) {
      const prior = active(inspect('cycle-before-' + i))[0].name
      nativeCheck('card', 0)
      await delay(380)
      const switched = inspect('cycle-after-' + i)
      assert.equal(switched.running, 1)
      assert.equal(new Set(active(switched).map((w) => w.name)).size, 1)
      assert.notEqual(active(switched)[0].name, prior)
      assert.equal(switched.metrics.stage_unconfirmed, 0)
    }
    log('PASS 40 automatic switches with native card messages and independent readback')
  } else {
    const old = active(enrolled)[0].name
    nativeCheck('card', 0)
    await delay(520)
    const switched = inspect('auto-switched')
    assert.notEqual(active(switched)[0].name, old)
    assert.equal(switched.metrics.flight_finished, 1)
    assert.equal(switched.metrics.stage_unconfirmed, 0)
    log('PASS animated group handoff', old, 'to', active(switched)[0].name)
    const extra = fixture('SlowProbe')
    await live('SlowProbe')
    await delay(700)
    let d = inspect('auto-late')
    assert.equal(d.stage.length, 5)
    assert.equal(d.metrics.auto_groups, 4)
    assert(d.stage.some((w) => w[0] === 'SlowProbe'))
    log('PASS newly opened window enrolled without input', extra.pid)
    await probeDo('SlowProbe', 'finish')
    await delay(590)
    assert.equal(inspect('auto-closed').stage.length, 4)
    await stagePage()
    await ui.click('[aria-label=窗口飞入飞出]')
    await ui.click('[aria-label=铺满工作区]')
    await delay(550)
    assert.equal(inspect('no-motion').settings.stageWide, false)
    await ui.click('[aria-label=关闭]')
    const count = () =>
      readFileSync(join(root, 'data', 'metrics.csv'), 'utf8').split(',flight_started,').length - 1
    const before = count()
    nativeCheck('card', 0)
    await delay(510)
    assert.equal(count(), before)
    log('PASS flight disabled, centered layout still switches')
  }
  await stagePage()
  await ui.button('停止自动并还原')
  await ui.wait('.stage-picker')
  await delay(370)
  const end = inspect('auto-off')
  assert.equal(end.stage.length, 0)
  assert.equal(end.settings.stageAuto, false)
  const final = end.windows
    .filter((w) => members.includes(w.name))
    .map((w) => [w.hwnd, ...w.rect])
    .sort((a, b) => a[0] - b[0])
  assert.deepEqual(final, slotRects(enrolled.stage))
  log('PASS disable auto restores all initial identities and geometry')
}
