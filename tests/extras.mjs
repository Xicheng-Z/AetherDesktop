// Additional release checks. All input stays within Aether's private test
// surfaces. The native process must be in probe-only mode before we proceed.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))
const base = ['LabProbe', 'WriterProbe', 'LayoutProbe']
const extra = ['SlowProbe', 'PairProbe', 'EditorProbe', 'MediaProbe']
const labels = new Set([...base, ...extra])
const snapshot = (ui) => ui.dom("window.__TAURI_INTERNALS__.invoke('snapshot')")
const mediaInfo = (ui) => ui.dom("window.__TAURI_INTERNALS__.invoke('wall_info')")
const sources = { local: '本地壁纸', engine: 'Wallpaper Engine' }

function verifyScope(ctx, step) {
  const data = ctx.inspect(step)
  assert.equal(data.running, 1)
  assert.equal(data.metrics.probe_only, 1)
  assert(data.windows.some((w) => w.pid === ctx.app.pid && w.name === 'Aether Desktop'))
  assert(data.stage.every((row) => labels.has(row[0])))
  return data
}

async function checkLive({ root, ui }, names) {
  const items = await ui.dom("window.__TAURI_INTERNALS__.invoke('list_windows')")
  const allowed = names.map((n) => join(root, n + '.exe').toLowerCase())
  assert(
    items.every((w) => allowed.includes(w.app.path.toLowerCase())),
    'unexpected application',
  )
  const handles = new Set(items.map((w) => w.hwnd))
  assert.equal(handles.size, items.length)
  return items
}

function intersects(a, b) {
  return a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

async function many(ctx) {
  const { ui, stagePage, until, fixture, delay, slotRects, log } = ctx
  const names = base.slice()
  const initial = verifyScope(ctx, 'many-initial')
  assert.equal(initial.stage.length, 4)
  assert.equal((await checkLive(ctx, names)).length, 4)
  for (const name of extra) {
    const file = join(ctx.root, name + '.exe')
    assert(
      ctx.probes.includes(name) && [file, file + '.trace', file + '.guard'].every((p) => existsSync(p)),
    )
  }

  async function verifyMany(step) {
    const current = await snapshot(ui)
    const state = verifyScope(ctx, step)
    const apps = await checkLive(ctx, names)
    const groups = current.stage.groups
    const members = groups.flatMap((g) => g.windows)
    assert.equal(groups.length, names.length)
    assert.equal(state.metrics.auto_groups, names.length)
    assert.equal(state.metrics.stage_unconfirmed, 0)
    assert.equal(state.stage.length, apps.length)
    assert.equal(members.length, apps.length)
    for (const g of groups) {
      assert(g.windows.length >= 1)
      assert.equal(new Set(g.windows.map((w) => w.app.name)).size, 1)
    }
    assert.deepEqual(new Set(members.map((w) => w.app.name)), new Set(names))
    const cards = state.windows.filter((w) => w.name === 'Aether Stage' && w.visible)
    const dock = state.windows.find((w) => w.name === 'Aether Dock' && w.visible)
    assert(dock)
    assert.equal(cards.length, 5, 'five cards should be visible in the form strip')
    const active = groups.find((g) => g.id === current.stage.active)
    assert(active)
    const live = state.windows.filter((w) => labels.has(w.name) && w.visible && !w.iconic)
    assert.deepEqual(new Set(live.map((w) => w.hwnd)), new Set(active.windows.map((w) => w.hwnd)))
    for (const [i, card] of cards.entries()) {
      assert(card.rect[2] > 80 && card.rect[3] > 32)
      assert(!intersects(card.rect, dock.rect))
      for (const other of cards.slice(0, i)) assert(!intersects(card.rect, other.rect))
      for (const win of live) {
        assert(card.rect[0] + card.rect[2] <= win.rect[0] + 4, 'active group covers the left strip')
        assert(!intersects(win.rect, dock.rect), 'active window covers Dock')
      }
    }
    assert.deepEqual(state.workArea, initial.workArea)
    log(
      'PASS',
      step,
      JSON.stringify({
        groups: groups.length,
        windows: members.length,
        cards: cards.map((w) => w.rect),
        active: live.map((w) => w.rect),
        dock: dock.rect,
      }),
    )
    return state
  }
  let last
  for (const name of extra) {
    const child = fixture(name)
    assert(child.pid)
    names.push(name)
    await until(
      async () => {
        const s = await snapshot(ui)
        return (
          s.stage.groups.length === names.length &&
          s.stage.groups.some((g) => g.windows.some((w) => w.pid === child.pid && w.app.name === name))
        )
      },
      'automatic group enrollment ' + name,
      8000,
    )
    await delay(570)
    if (names.length >= 6) last = await verifyMany('many-' + names.length)
  }
  if (await ui.has('[aria-label=关闭]')) {
    await ui.click('[aria-label=关闭]')
    await ctx.restoreClean()
  }
  for (let attempt = 0; attempt < 3; attempt++) {
    if (attempt) {
      ctx.nativeCheck('panel')
      await ui.wait('.surface.spaces')
      await delay(200)
      ctx.nativeCheck('showcard')
      await delay(700)
    }
    await ctx.captureMedia('five-groups')
    if (existsSync(join(ctx.root, 'media-five-groups.png'))) break
  }
  const order = async () => (await snapshot(ui)).stage.groups.map((g) => g.id)
  const original = await order()
  const front = (await snapshot(ui)).stage.active
  ctx.nativeCheck('wheel', 1)
  await delay(460)
  assert.notDeepEqual(await order(), original)
  assert.equal((await snapshot(ui)).stage.active, front)
  ctx.nativeCheck('wheel', 0)
  await delay(460)
  assert.deepEqual(await order(), original)
  log('PASS scroll over five cards and back, foreground unchanged')
  await stagePage()
  await ui.wait('.staging[data-mode=auto] .front')
  await ui.shot('auto-many')
  await ui.button('停止自动并还原')
  await ui.wait('.stage-picker')
  await delay(400)
  const after = verifyScope(ctx, 'many-restored')
  assert.equal(after.stage.length, 0)
  const actual = after.windows
    .filter((w) => names.includes(w.name))
    .map((w) => [w.hwnd, ...w.rect])
    .sort((a, b) => a[0] - b[0])
  assert.deepEqual(actual, slotRects(last.stage))
  assert.deepEqual(after.workArea, initial.workArea)
  log('PASS all enrolled windows restored', actual.length)
}

function synthetic(ctx, mode) {
  return JSON.parse(
    execFileSync('py', ['-X', 'utf8', join(here, 'make_media.py'), ctx.root, mode], {
      windowsHide: true,
      encoding: 'utf8',
      timeout: 100000,
    }),
  )
}

async function readRenderer(ctx, kind, paused) {
  const view = await ctx.wallSurface()
  try {
    const state = await ctx.until(
      async () => {
        const v = await view.dom(
          '(' +
            (() => {
              const v = document.querySelector('video'),
                img = document.querySelector('img')
              const bitmap = document.querySelector('canvas')
              if (v)
                return {
                  element: 'video',
                  width: v.videoWidth,
                  height: v.videoHeight,
                  ready: v.readyState,
                  paused: v.paused,
                  loop: v.loop,
                  muted: v.muted,
                  volume: v.volume,
                  time: v.currentTime,
                }
              if (img)
                return {
                  element: 'img',
                  width: img.naturalWidth,
                  height: img.naturalHeight,
                  complete: img.complete,
                }
              if (bitmap) return { element: 'canvas', width: bitmap.width, height: bitmap.height }
              return null
            }) +
            ')()',
        )
        if (!v || v.width <= 0 || v.height <= 0) return false
        if (kind === 'video') return v.element === 'video' && v.ready >= 2 && v.paused === paused && v
        if (paused) return v.element === 'canvas' && v
        return v.element === 'img' && v.complete && v
      },
      'media renderer ' + kind,
      9000,
    )
    if (kind === 'video') {
      assert(state.loop && state.muted && state.volume === 0, 'muted loop required')
      await ctx.delay(420)
      state.after = await view.dom("document.querySelector('video').currentTime")
      const movement = Math.abs(state.after - state.time)
      if (paused) assert(movement < 0.025, 'paused video time advanced')
      else assert(movement > 0.05, 'video failed to advance')
    }
    return state
  } finally {
    view.sock.close()
  }
}

async function media(ctx) {
  const { ui, root, stagePage, log, until, delay, captureMedia } = ctx
  const initial = verifyScope(ctx, 'media-before')
  assert.equal(initial.stage.length, 4)
  assert.equal((await checkLive(ctx, base)).length, 4)
  assert((await snapshot(ui)).profile.settings.stageDesktop)
  const ffmpeg =
    ctx.ffmpeg ||
    process.env.AETHER_TEST_FFMPEG ||
    join(dirname(root), 'video-tools', 'imageio_ffmpeg', 'binaries', 'ffmpeg-win-x86_64-v9.0.2.exe')
  assert(existsSync(ffmpeg), 'set AETHER_TEST_FFMPEG to the local test ffmpeg.exe')
  const created = synthetic(ctx, ffmpeg)
  log('synthetic media', JSON.stringify(created))
  const metrics = () =>
    readFileSync(join(root, 'data', 'metrics.csv'), 'utf8')
      .trim()
      .split(/\r?\n/)
  const count = (name, ok = true) =>
    metrics().filter((line) => {
      const [, k, value] = line.split(',')
      return k === name && Number(value) === Number(ok)
    }).length
  const released = () => count('wall_released')
  await stagePage()
  await ui.click('.stage-wall-open')
  await ui.wait('.wall-picker .wall-results[aria-busy=false]')
  const cardCount = () => ui.dom('document.querySelectorAll(".wall-card").length')
  const list = await ui.dom("window.__TAURI_INTERNALS__.invoke('wall_library')")
  assert.equal(list.length, created.local + created.engine, 'only synthetic catalog entries expected')
  assert(
    list.every(
      (r) =>
        !/[^a-zA-Z0-9]/.test(r.id) && !('path' in r) && !('thumb' in r) && r.title.startsWith('QA-'),
    ),
  )
  assert.equal(new Set(list.map((r) => r.id)).size, list.length)
  assert.equal(await cardCount(), list.length)
  assert(await ui.has('.wall-card[data-kind=web]:disabled'))
  await ui.click('.wall-sources [aria-label="Wallpaper Engine"]')
  assert.equal(await cardCount(), created.engine)
  await ui.select('[aria-label=壁纸类型]', 'preview')
  assert.equal(await cardCount(), 2)
  await ui.select('[aria-label=壁纸类型]', '')
  await ui.click('.wall-sources [aria-label=本地壁纸]')
  assert.equal(await cardCount(), created.local)
  await ui.click('.wall-sources [aria-label=全部]')
  await ui.field('[aria-label=搜索壁纸]', 'QA-Photo')
  assert.equal(await cardCount(), 1)
  await ui.key('a', 'KeyA', 65, 2)
  await ui.key('Backspace', 'Backspace', 8)
  await until(async () => (await cardCount()) === list.length, 'clear filter')
  await ui.click('[aria-label=刷新壁纸库]')
  await ui.wait('.wall-results[aria-busy=false]')
  assert.equal(await cardCount(), list.length)
  await ui.shot('wall-library')
  log('PASS source, kind, title, reload and traversal-preview rejection')
  const button = async (label) => {
    const i = await ui.dom(
      'Array.from(document.querySelectorAll(".wall-current button")).findIndex(b=>b.textContent.trim()===' +
        JSON.stringify(label) +
        ')',
    )
    assert(i >= 0, 'missing background action ' + label)
    await ui.click('.wall-current button', i)
  }
  async function action(tag, title, file, kind, source = sources.local, paused = false) {
    const loading = count('wall_loaded')
    const failed = count('wall_loaded', false)
    const unloaded = released()
    if (title) {
      const item = list.find((v) => v.title === title)
      assert(item && item.source === source)
      const label = (item.kind === 'scene' ? '使用预览' : '应用') + ' · ' + title
      await ui.click('.wall-card[aria-label="' + label + '"]')
    } else await button(kind === 'builtin' ? '恢复默认' : paused ? '暂停播放' : '恢复播放')
    const broken = tag === 'broken'
    const settled = await until(
      async () => {
        const s = await mediaInfo(ui)
        if (s.kind !== kind || !!s.issue !== broken || s.paused !== paused) return false
        if (kind !== 'builtin' && s.source !== source) return false
        if (broken && (count('wall_loaded', false) <= failed || released() <= unloaded)) return false
        if (kind === 'builtin' && released() <= unloaded) return false
        if (!broken && kind !== 'builtin' && count('wall_loaded') <= loading) return false
        return s
      },
      'background state ' + tag,
      broken ? 21000 : 10500,
    )
    const database = synthetic(ctx, '--read')
    if (kind === 'builtin') assert(database.builtin)
    else {
      assert(!database.builtin && database.paused === paused && database.source === source)
      assert.equal(database.file, file)
    }
    const render =
      broken || kind === 'builtin' ? { released: true } : await readRenderer(ctx, kind, paused)
    const check = verifyScope(ctx, 'media-' + tag)
    assert.deepEqual(check.workArea, initial.workArea)
    assert.equal(check.stage.length, initial.stage.length)
    assert(check.windows.some((w) => w.name === 'Aether Canvas' && w.visible))
    if (broken || kind === 'builtin')
      assert(!check.windows.some((w) => w.name === 'Aether Media' && w.visible))
    if (broken) {
      await ui.wait('.wall-notice.problem')
      await ui.shot('wall-fallback')
    }
    await captureMedia(tag)
    log(
      'PASS media',
      tag,
      JSON.stringify({ kind, paused, source: settled.source, issue: !!settled.issue, render }),
    )
  }
  await action('image', 'QA-Photo', 'QA-Photo.png', 'image')
  await action('gif', 'QA-Loop', 'QA-Loop.gif', 'gif')
  await action('gif-paused', null, 'QA-Loop.gif', 'gif', sources.local, true)
  await action('gif-resumed', null, 'QA-Loop.gif', 'gif')
  await action('video', 'QA-Movie', 'QA-Movie.mp4', 'video')
  await action('video-paused', null, 'QA-Movie.mp4', 'video', sources.local, true)
  await action('video-resumed', null, 'QA-Movie.mp4', 'video')
  await action('engine-video', 'QA-Engine', 'EngineFixtures/clip/movie.mp4', 'video', sources.engine)
  assert(await ui.has('.wall-card[data-kind=scene]:disabled'))
  log('PASS preview-only scene cannot be applied as wallpaper')
  await action('broken', 'QA-Broken', 'QA-Broken.mp4', 'video')
  await action('after-error', 'QA-Photo', 'QA-Photo.png', 'image')
  await action('builtin', null, null, 'builtin')
  await ui.click('[aria-label=关闭背景选择]')
  await ui.wait('.staging')
  await delay(220)
  log(
    'PASS silent motion, paused decoder, preview-only scene, malformed file fallback and renderer release',
  )
}

export async function extras(ctx) {
  assert(existsSync(join(ctx.root, 'probe-only.flag')) && existsSync(join(ctx.root, 'portable.flag')))
  assert(ctx.app && ctx.app.exitCode === null)
  const initial = await snapshot(ctx.ui)
  assert(initial.profile.settings.stage && initial.profile.settings.stageAuto)
  if (ctx.suite === 'auto-many') return many(ctx)
  if (ctx.suite === 'auto-media') return media(ctx)
  throw Error('unsupported extra suite')
}
