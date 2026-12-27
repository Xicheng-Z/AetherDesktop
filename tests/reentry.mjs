// Two temporary programs, two orderly launches, no global key or pointer injection.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { join, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'
const tests = dirname(fileURLToPath(import.meta.url))
export async function reentry({
  ui,
  dock,
  root,
  inspect,
  delay,
  log,
  probeDo,
  finish,
  start,
  stagePage,
  restoreClean,
}) {
  const call = (cmd, params = {}) =>
    ui().dom(
      'window.__TAURI_INTERNALS__.invoke(' + JSON.stringify(cmd) + ',' + JSON.stringify(params) + ')',
    )
  const visible = (s, name) => s.windows.find((w) => w.name === name && w.visible && !w.iconic)
  const verify = (s) => {
    const canvas = visible(s, 'Aether Canvas'),
      header = visible(s, 'Aether Header')
    assert(canvas && header && visible(s, 'Aether Dock'))
    assert.equal(s.metrics.header_composite, 1)
    assert.deepEqual(header.rect.slice(0, 3), canvas.rect.slice(0, 3))
    assert.equal(header.rect[3], Math.round((34 * header.dpi) / 96))
    assert(s.bottomHit.every((v) => ['Aether Dock', 'Aether Edge'].includes(v)))
    assert(canvas.rect[3] > s.workArea[3])
  }
  const py = (file, ...args) =>
    execFileSync('py', ['-X', 'utf8', join(tests, file), root, ...args], {
      encoding: 'utf8',
      windowsHide: true,
    })
  const orig = inspect('on')
  verify(orig)
  assert.equal(orig.stage.length, 2)
  const fields = orig.stage.map((w) => w[0])
  assert(fields.every((n) => ['WriterProbe', 'LabProbe'].includes(n)))
  await ui().click('[data-section=look]')
  await ui().button('浅色')
  await delay(300)
  await ui().shot('light')
  await dock().shot('dock')
  const initial = inspect('light')
  assert.equal(initial.settings.theme, 'light')
  const ff =
    process.env.AETHER_TEST_FFMPEG ||
    join(dirname(root), 'video-tools', 'imageio_ffmpeg', 'binaries', 'ffmpeg-win-x86_64-v9.0.2.exe')
  py('make_media.py', ff)
  const image = (await call('wall_library')).find((i) => i.title === 'QA-Photo')
  assert(image)
  await call('wall_choose', { id: image.id })
  await delay(800)
  const current = inspect('photo')
  verify(current)
  assert.equal(current.metrics.wall_layers, 2)
  log('PASS header and static wallpaper', py('header_readback.py', 'photo').trim())
  await stagePage()
  await ui().shot('stage')
  const hidden = initial.windows.find((w) => w.name.endsWith('Probe') && w.iconic).name
  await probeDo(hidden, 'hide')
  await delay(300)
  await finish()
  const closed = inspect('clean-with-residual')
  assert.equal(closed.running, 0)
  assert.equal(closed.stage.length, 1)
  assert.equal(closed.stage[0][0], hidden)
  log('PASS clean exit with exactly one unresolved hidden window')
  await start()
  await ui().wait('.center')
  await delay(400)
  const resume = inspect('restart')
  verify(resume)
  assert.equal(resume.stage.length, 2)
  assert.equal(resume.metrics.wall_layers, 2)
  assert.equal((await call('snapshot')).paused, false)
  await probeDo(hidden, 'show')
  await delay(650)
  const again = inspect('restored-member')
  assert.equal(again.stage.length, 2)
  assert.deepEqual(
    again.stage.find((w) => w[0] === hidden),
    closed.stage[0],
  )
  log('PASS unpaused after restart, originals retained and reappearing identity not duplicated')
  await stagePage()
  await ui().button('停止自动并还原')
  await delay(400)
  const manual = inspect('manual')
  assert.equal(manual.stage.length, 0)
  assert(!manual.settings.stageAuto)
  verify(manual)
  await ui().click('[aria-label=独立桌面]')
  await delay(340)
  const off = inspect('off')
  assert(!visible(off, 'Aether Canvas') && !visible(off, 'Aether Header'))
  await ui().click('[aria-label=返回桌面]')
  await restoreClean()
  await delay(660)
  const back = inspect('reentered')
  verify(back)
  assert.equal(back.metrics.desktop_return, 1)
  assert(back.settings.stageDesktop && !back.settings.stageAuto)
  assert.deepEqual(back.workArea, orig.workArea)
  log('PASS manual mode desktop, hide and reenter with settings shortcut, workarea unchanged')
  log('header return', py('header_readback.py', 'empty').trim())
  await ui().wait('.staging')
  log('PASS native header reopens staging')
}
