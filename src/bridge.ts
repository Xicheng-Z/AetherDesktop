import { invoke } from '@tauri-apps/api/core'
import { create } from 'zustand'

export interface Rect {
  x: number
  y: number
  w: number
  h: number
}
export interface Monitor {
  id: string
  device: string
  label: string
  bounds: Rect
  work: Rect
  dpi: number
  primary: boolean
}
export interface Application {
  name: string
  path: string
}
export interface Win {
  hwnd: number
  pid: number
  born: string
  app: Application
  title: string
  rect: Rect
  screen: Monitor
  maximized: boolean
  minimized: boolean
}
export interface Space {
  id: string
  name: string
  icon: string
  color: string
  quiet: boolean
  shortcut: number
  directKey?: string
  windows: Win[]
}
export interface Settings {
  theme: string
  frost: boolean
  motion: boolean
  dock: boolean
  launcher: boolean
  workspace: boolean
  stage: boolean
  stageAuto: boolean
  stageDesktop: boolean
  stageWide: boolean
  stageFlight: boolean
  stageRecent: boolean
  size: number
  opacity: number
  margin: number
  offset: number
  monitor: string
  hide: string
  hotkey: string
  fallback: string
  switchKey: string
  eco: boolean
  hardware: boolean
}
export interface Snapshot {
  hardware: boolean
  stage: {
    active: number
    groups: { id: number; windows: Win[] }[]
    issue: string
    recovery: boolean
  } | null
  diagnostics: boolean
  profile: { settings: Settings; pins: Application[]; spaces: Space[] }
  paused: boolean
  quiet: boolean
  autostart: boolean
  undo: boolean
  keys: { launcher: string; switch: string; emergency: boolean; direct: string[]; problems: string[] }
  recovery: string
  screens: Monitor[]
  indexed: number
  indexing: boolean
  dir: string
}
export interface Route {
  page: string
  path: string
  seq: number
}
export interface Group {
  app: Application
  count: number
  active: boolean
  pinned: boolean
}
export interface Desktop {
  groups: Group[]
  collapsed: boolean
  hidden: boolean
  rect: Rect
  screens: Monitor[]
}
export interface Action {
  id: string
  label: string
  kind: string
  sub: string
  path: string
}
export interface Slot {
  target: Win
  candidates: Win[]
  selected: number | null
}
export interface Plan {
  space: Space
  slots: Slot[]
  undo: boolean
}
export interface Report {
  launched: number
  cancelled: boolean
  applied: number
  skipped: number
  notes: string[]
}
interface UI {
  data: Snapshot
  route: Route
  desk: Desktop
  icons: Record<string, string>
  message: string
  busy: boolean
  plan: Plan | null
  report: Report | null
}
export const useUI = create<UI>(() => ({
  data: null!,
  route: { page: '', path: '', seq: 0 },
  desk: { groups: [], collapsed: false, hidden: true, rect: { x: 0, y: 0, w: 0, h: 0 }, screens: [] },
  icons: {},
  message: '',
  busy: false,
  plan: null,
  report: null,
}))
export const binding = (v: Space) => v.directKey || (v.shortcut ? 'Ctrl+Alt+' + v.shortcut : '')
export const state = useUI.getState
export const set = useUI.setState
export const api = invoke
let timer = 0
export function toast(text: unknown) {
  window.clearTimeout(timer)
  set({ message: String(text) })
  timer = window.setTimeout(() => set({ message: '' }), 3600)
}
export const go = (page: string, path = '') => api('navigate', { page, path }).catch(toast)
export const close = () => api('dismiss').catch(toast)
export const ctl = (action: string) => api('control', { action }).catch(toast)
export const prefs = (patch: Partial<Settings>) =>
  api('preferences', { settings: { ...state().data.profile.settings, ...patch } })
export const pin = (path: string, position: number) =>
  api('pin', { path, position })
    .then(() => true)
    .catch((e) => {
      toast(e)
      return false
    })
export const windows = () => api<Win[]>('list_windows')

// Each WebView pins mounted icons. Keep a bounded warm set rather than
// retaining a data URL for every application ever seen by the launcher.
const queue = new Set<string>()
const mounted = new Map<string, number>()
const recent = new Map<string, number>()
let bytes = 0
let generation = 0
let pending = false
let pruning = false
let dockPaths: Set<string> | undefined

export function trimIcons() {
  if (pruning) return
  pruning = true
  queueMicrotask(() => {
    pruning = false
    const hidden = !dockPaths && !state().route.page
    const count = hidden ? 32 : 96
    const budget = hidden ? 640 * 1024 : 2 * 1024 * 1024
    let next: Record<string, string> | undefined
    for (const [path, size] of recent) {
      if (mounted.has(path)) continue
      if ((!dockPaths || dockPaths.has(path)) && recent.size <= count && bytes <= budget) continue
      next ??= { ...state().icons }
      delete next[path]
      recent.delete(path)
      bytes -= size
    }
    if (next) set({ icons: next })
  })
}

export function retainDockIcons(groups: Group[]) {
  dockPaths = new Set(groups.map((g) => g.app.path))
  trimIcons()
}

function schedule() {
  if (pending || !queue.size) return
  pending = true
  window.setTimeout(async () => {
    const epoch = generation
    const paths = Array.from(queue).slice(0, 24)
    try {
      if (!paths.length) return
      const values = await api<Record<string, string>>('icons', { paths })
      if (epoch !== generation) return
      const icons = { ...state().icons }
      for (const [path, uri] of Object.entries(values)) {
        if (!mounted.has(path)) continue
        icons[path] = uri
        const size = path.length * 2 + uri.length
        bytes += size - (recent.get(path) ?? 0)
        recent.set(path, size)
      }
      set({ icons })
      trimIcons()
    } catch {
      // Keep the fallback glyph. A remount or reload retries missing icons.
    } finally {
      if (epoch === generation) for (const path of paths) queue.delete(path)
      pending = false
      schedule()
    }
  }, 5)
}

export function request(path: string) {
  if (!path) return
  mounted.set(path, (mounted.get(path) ?? 0) + 1)
  const size = recent.get(path)
  if (size !== undefined) {
    recent.delete(path)
    recent.set(path, size)
  } else {
    queue.add(path)
    schedule()
  }
  return () => {
    const count = mounted.get(path) ?? 0
    if (count > 1) mounted.set(path, count - 1)
    else {
      mounted.delete(path)
      queue.delete(path)
      trimIcons()
    }
  }
}

export function resetIcons() {
  generation++
  bytes = 0
  recent.clear()
  queue.clear()
  set({ icons: {} })
  for (const path of mounted.keys()) queue.add(path)
  schedule()
}

export async function begin(id: string) {
  if (state().busy) return
  set({ busy: true, plan: null, report: null, message: '' })
  try {
    const plan = await api<Plan>('plan', { id })
    if (plan.slots.every((s) => s.selected !== null)) {
      set({ busy: false })
      await commit(
        plan,
        plan.slots.map((s) => String(s.selected)),
      )
    } else {
      set({ plan })
      await go('restore')
    }
  } catch (e) {
    if (!state().route.page) await go('spaces')
    toast(e)
  } finally {
    set({ busy: false })
  }
}
export async function commit(plan: Plan, targets: string[]) {
  if (state().busy) return
  set({ busy: true, message: '' })
  const choices = plan.slots.map(({ candidates }, i) => {
    const v = candidates.find((w) => w.hwnd === Number(targets[i]))
    return { hwnd: v?.hwnd ?? 0, pid: v?.pid ?? 0, born: v?.born ?? '', launch: targets[i] === 'launch' }
  })
  try {
    const report = await api<Report>('restore', { id: plan.space.id, version: plan.space, choices })
    if (!report.notes.length && report.skipped === 0) {
      await close()
      set({ plan: null, report: null })
    } else {
      set({ plan, report })
      await go('restore')
    }
  } catch (e) {
    if (!state().route.page) await go('spaces')
    toast(e)
  } finally {
    set({ busy: false })
  }
}
