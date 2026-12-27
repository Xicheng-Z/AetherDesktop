// Opt-in release scenario. Only Aether controls its own named pop-out.
// The read-only Python helper never invokes an engine command or stores an image.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { appendFileSync, existsSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const helper = join(dirname(fileURLToPath(import.meta.url)), 'engine_state.py')

export async function engineTest({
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
}) {
  assert.equal(process.argv.at(-1), 'auto-engine', 'requires the explicit auto-engine suite')
  for (const marker of ['probe-only.flag', 'portable.flag']) assert(existsSync(join(root, marker)))
  const initial = inspect('engine-guard')
  assert.equal(initial.running, 1)
  assert.equal(initial.metrics.probe_only, 1)
  assert.equal(initial.stage.length, 4)
  assert(initial.stage.every(([name]) => ['LayoutProbe', 'LabProbe', 'WriterProbe'].includes(name)))
  assert(initial.windows.some((w) => w.pid === app.pid && w.name === 'Aether Canvas' && w.visible))

  const evidence = join(root, 'engine-state.jsonl')
  const observations = (key) =>
    readFileSync(join(root, 'data', 'metrics.csv'), 'utf8')
      .split(/\r?\n/)
      .map((line) => line.split(','))
      .filter((row) => row[1] === key && row.length === 3)
      .map((row) => Number(row[2]))
  const count = (key) => observations(key).filter((n) => n === 1).length
  const probe = (mode) =>
    JSON.parse(
      execFileSync('py', ['-X', 'utf8', helper, root, String(app.pid), mode], {
        windowsHide: true,
        encoding: 'utf8',
        timeout: 30000,
      }),
    )
  const first = probe('status')
  assert.equal(first.count, 0, 'unexpected pre-existing test pop-out')
  function record(step, state) {
    const data = {
      utc: new Date().toISOString(),
      step,
      testPid: app.pid,
      ...state,
      opens: count('engine_open'),
      closes: count('engine_closed'),
      layers: observations('wall_layers').at(-1) ?? 0,
      mediaFlights: count('flight_media'),
    }
    appendFileSync(evidence, JSON.stringify(data) + '\n', 'utf8')
    assert.equal(state.pid, first.pid, 'original engine pid changed')
    assert.equal(state.bornUs, first.bornUs, 'original engine birth time changed')
    return state
  }
  record('baseline', first)
  log('PASS unique existing engine', first.pid, first.bornUs, 'no matching pop-out')
  const info = () =>
    ui.dom(
      "window.__TAURI_INTERNALS__.invoke('wall_info').then(v=>({kind:v.kind,paused:v.paused,ok:v.issue===''}))",
    )
  const status = async (kind, paused) => {
    const v = await info()
    assert(v.ok, 'Aether reported a wallpaper failure')
    return v.kind === kind && v.paused === paused
  }
  const picker = async () => {
    await stagePage()
    await ui.click('.stage-wall-open')
    await ui.wait('.wall-picker .wall-results[aria-busy=false]', 12000)
    // In --probe-only mode the Rust catalog admits just the built-in
    // shimmering_particles scene, never an arbitrary workshop project.
    assert(
      await ui.dom(
        "window.__TAURI_INTERNALS__.invoke('wall_library').then(rows=>rows.length===1 && rows[0].live===true && rows[0].kind==='scene' && rows[0].source==='Wallpaper Engine')",
      ),
      'unexpected isolated catalog',
    )
    assert(
      await ui.dom(
        'document.querySelectorAll(".wall-card").length===1 && document.querySelectorAll(".wall-engine-play").length===1',
      ),
    )
    assert(await ui.has('.wall-tile .wall-card[data-kind=scene][data-source="Wallpaper Engine"]'))
  }
  const control = async (label) => {
    const selector = '.wall-current button'
    const index = await until(async () => {
      const i = await ui.dom(
        'Array.from(document.querySelectorAll(".wall-current button")).findIndex(b=>!b.disabled && b.textContent.trim()===' +
          JSON.stringify(label) +
          ')',
      )
      return i >= 0 ? { i } : false
    }, 'wall control ' + label)
    await ui.click(selector, index.i)
  }
  async function confirmOpen(step, resume = false) {
    const n = count('engine_open')
    const layers = observations('wall_layers').length
    if (resume) await control('恢复播放')
    else await ui.click('.wall-engine-play')
    const selector = '.wall-engine-confirm [aria-label="开始播放"]'
    await ui.wait(selector)
    assert.equal(count('engine_open'), n, 'pop-out requested without confirmation')
    const waiting = record(step + '-before-confirm', probe('status'))
    assert.equal(waiting.count, 0)
    await ui.click(selector)
    await until(
      async () =>
        (await status('engine', false)) &&
        count('engine_open') > n &&
        observations('wall_layers').length > layers &&
        observations('wall_layers').at(-1) === 2,
      'dedicated engine and both wallpaper layers',
      14500,
    )
    await delay(390)
    const opened = record(step, probe('status'))
    assert.equal(count('engine_open'), n + 1, 'expected exactly one request')
    assert.equal(opened.count, 1)
    assert(opened.dedicated[0].visible)
    assert.equal(inspect(step).metrics.wall_layers, 2)
    log('PASS', step, 'one named renderer, same original process, canvas and edge attached')
    return opened.dedicated[0].sequence
  }
  async function verifyMotion(step, dynamic) {
    await delay(580)
    let state = record(step, probe('sample'))
    if (state.delta.pairs < 40) {
      log('guarded sample obstructed; bringing up the isolated Aether selector')
      nativeCheck('panel')
      await ui.wait('.surface.spaces')
      await delay(480)
      state = record(step + '-retry', probe('sample'))
      await ui.key('Escape', 'Escape', 27)
      await restoreClean()
    }
    assert.equal(state.count, 1)
    const d = state.delta
    assert(d.pairs >= 40, 'not enough unobstructed Aether canvas points')
    if (dynamic)
      assert(
        d.changed >= 3 && d.movingIntervals >= 2 && d.sumAbsRgb > 0,
        'no sustained change on exposed Aether pixels',
      )
    log('PASS', step, 'aggregate changes', JSON.stringify(d))
  }
  async function closeRenderer(label, step, kind, paused) {
    const before = count('engine_closed')
    await control(label)
    await until(
      async () => (await status(kind, paused)) && count('engine_closed') > before,
      'named renderer removed for ' + step,
      10500,
    )
    await delay(280)
    const closed = record(step, probe('status'))
    assert.equal(closed.count, 0)
    assert.equal(count('engine_closed'), before + 1)
    log('PASS', step, 'only dedicated window withdrawn, original engine remains')
  }
  async function dismiss() {
    await ui.click('[aria-label="关闭背景选择"]')
    await ui.click('[aria-label="关闭"]')
    await restoreClean()
  }

  await picker()
  assert(await status('builtin', false))
  const original = await confirmOpen('engine-playing')
  await dismiss()
  await verifyMotion('engine-motion', true)
  await picker()
  await closeRenderer('暂停播放', 'engine-paused', 'engine', true)
  const resumed = await confirmOpen('engine-resumed', true)
  assert.notEqual(resumed, original, 'resume must create a fresh dedicated window')
  await dismiss()
  await verifyMotion('engine-resumed-motion', true)
  const flights = count('flight_media')
  const completions = count('flight_finished')
  nativeCheck('card', 0)
  await until(
    () => count('flight_media') > flights && count('flight_finished') > completions,
    'live engine flight',
    6500,
  )
  await delay(380)
  const switched = inspect('engine-flight')
  assert.equal(switched.metrics.wall_layers, 2)
  assert.equal(switched.metrics.flight_media, 1)
  assert.equal(switched.metrics.stage_unconfirmed, 0)
  assert.equal(record('engine-flight', probe('status')).dedicated[0].sequence, resumed)
  log('PASS group handoff used the existing engine surface')

  await picker()
  await closeRenderer('恢复默认', 'engine-default', 'builtin', false)
  const last = await confirmOpen('engine-before-exit')
  assert.notEqual(last, resumed)
  await dismiss()
  const closes = count('engine_closed')
  await finish()
  assert.equal(app.exitCode, 0, 'Aether exit must be normal')
  await until(() => count('engine_closed') > closes, 'exit closure receipt', 4500)
  const end = record('engine-after-exit', probe('exit'))
  assert.equal(end.count, 0)
  assert.equal(count('engine_open'), 3)
  assert.equal(count('engine_closed'), 3)
  assert(!observations('engine_closed').includes(0), 'a named renderer failed to close')
  log(
    'PASS 3 dedicated renderer lifetimes, normal Aether exit, original engine unchanged',
    end.pid,
    end.bornUs,
  )
}
