import { writeFileSync, renameSync, unlinkSync } from 'node:fs'
import { join } from 'node:path'
import assert from 'node:assert/strict'
export async function testFiles({ ui, root, inspect, until, log, delay }) {
  const dir = join(root, 'data', 'SearchFixtures')
  const command = (key, args = {}) =>
    ui.dom('window.__TAURI_INTERNALS__.invoke(' + JSON.stringify(key) + ',' + JSON.stringify(args) + ')')
  const status = () => command('file_status')
  const find = (query, filesOnly = true) => command('search', { query, filesOnly })
  const before = inspect('isolated-files')
  assert.equal(before.metrics.probe_only, 1)
  const initial = await until(async () => {
    const r = await status()
    return !r.scanning && r.count >= 8 && r
  }, 'fixture index')
  assert.deepEqual(initial.roots, [dir])
  assert.equal(initial.count, 8)
  assert.equal(initial.options.folders_only,false)
  assert.equal(initial.limited,undefined)
  assert.equal(initial.partial_watch,false)
  const first = await find('gdsx')
  assert.equal(first.length, 3)
  assert.equal((await find('gaodengshuxue')).length, 3)
  assert.equal((await find('*.pdf')).length, 2)
  assert.equal((await find('课程 报告')).length, 1)
  assert.equal((await find('HELLOworld'))[0].label, 'Hello World.txt')
  assert.equal((await find('课程'))[0].kind, 'folder')
  assert.equal((await find('script'))[0].kind, 'locate')
  assert.equal((await find('QA-test-contents')).length, 0)
  assert.equal((await find('')).length, 0)
  assert((await find('1+2', false))[0].kind === 'calc')
  const same = await find('高等数学期末报告.pdf', false)
  assert.equal(same[0].kind, 'file')
  assert.notEqual(same[0].sub, same[1].sub)
  assert.notEqual(same[0].id, same[1].id)
  log(
    'PASS Chinese names, pinyin, acronym, case, folder, script safety, extension, duplicates and arithmetic',
  )
  await ui.click('.quick-search')
  await ui.wait('#search')
  await ui.field('#search', '高等数学')
  await until(
    async () => await ui.dom('document.querySelectorAll(".result[data-kind=file]").length===3'),
    'launcher mixed results',
  )
  await ui.click('[aria-label=只看文件]')
  await until(
    async () => await ui.dom('document.querySelectorAll(".result .file-parent").length===3'),
    'file result rows',
  )
  const shown = await ui.dom('Array.from(document.querySelectorAll(".file-parent"),n=>n.innerText)')
  assert(shown.some((s) => s.endsWith('课程')) && shown.some((s) => s.endsWith('归档')))
  await ui.shot('file-search')
  await ui.field('#search', '新增资料')
  const name = join(dir, '新增资料.txt')
  writeFileSync(name, 'QA')
  await until(async () => await ui.has('.result[title$="新增资料.txt"]'), 'created live', 7500)
  const old = (await find('新增资料'))[0]
  const next = join(dir, '重命名资料.txt')
  renameSync(name, next)
  assert.equal((await find('新增资料')).length, 0)
  await ui.field('#search', '重命名')
  await until(async () => await ui.has('.result[title$="重命名资料.txt"]'), 'renamed live', 7500)
  assert((await status()).version !== initial.version)
  let blocked = false
  try {
    await command('open_item', { id: old.id, reveal: false })
  } catch {
    blocked = true
  }
  assert(blocked)
  const hit = (await find('重命名'))[0]
  unlinkSync(next)
  assert.equal((await find('重命名')).length, 0)
  let gone = false
  try {
    await command('open_item', { id: hit.id, reveal: true })
  } catch {
    gone = true
  }
  assert(gone)
  await until(async () => !(await ui.has('.result[title$="重命名资料.txt"]')), 'delete live', 7500)
  log('PASS background create, rename, delete, stale ID rejected')
  await ui.click('.file-settings')
  await ui.wait('[aria-label=搜索文件与文件夹]')
  await ui.shot('file-scope')
  const toggle='[aria-label=扫描所有本地固定盘]'
  await ui.click(toggle)
  await until(async()=>(await status()).options.folders_only,'personal scope')
  await ui.click(toggle)
  await until(async()=>!(await status()).options.folders_only,'fixed drive scope')
  assert.deepEqual((await status()).roots,[dir])
  log('PASS default all drives, personal switch, back to full mode, test remains bounded')
  await ui.click('[aria-label=搜索文件与文件夹]')
  await until(async () => (await status()).options.disabled, 'disable')
  assert.equal((await find('gdsx')).length, 0)
  await ui.click('[aria-label=搜索文件与文件夹]')
  await until(async () => (await find('gdsx')).length === 3, 'enable')
  await ui.click('[aria-label=刷新文件索引]')
  await delay(530)
  assert.equal((await find('gdsx')).length, 3)
  log('PASS settings navigation, disable, re-enable and manual refresh')
}
