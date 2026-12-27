import { createRoot } from 'react-dom/client'
import { useLayoutEffect, useEffect } from 'react'
import { getCurrentWindow } from '@tauri-apps/api/window'
import {
  api,
  useUI,
  set,
  state,
  ctl,
  begin,
  close,
  resetIcons,
  retainDockIcons,
  trimIcons,
  toast,
  type Snapshot,
  type Route,
  type Desktop,
  type Monitor,
} from './bridge'
import { Dock, Menu } from './Dock'
import { Launcher } from './Launcher'
import { Center } from './Center'
import { Status } from './common'
import './style.css'
import './spaces.css'

const currentWindow = getCurrentWindow()
const listen = currentWindow.listen.bind(currentWindow)
const dock = currentWindow.label === 'dock'
document.documentElement.dataset.view = dock ? 'dock' : 'main'
const systemDark = matchMedia('(prefers-color-scheme: dark)')
function theme(snapshot: Snapshot) {
  const s = snapshot.profile.settings
  if (!s.frost || s.eco || snapshot.quiet) document.documentElement.style.removeProperty('--frost')
  document.documentElement.dataset.theme =
    s.theme === 'system' ? (systemDark.matches ? 'dark' : 'light') : s.theme
  document.documentElement.dataset.motion = String(s.motion && !s.eco && !snapshot.quiet)
  document.documentElement.style.setProperty('--opacity', String(s.opacity / 100))
}
systemDark.addEventListener('change', () => {
  theme(state().data)
  if (!dock) void ctl('material')
})
window.addEventListener('contextmenu', (e) => {
  if (!(e.target instanceof HTMLInputElement)) e.preventDefault()
})
window.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && !e.isComposing && !dock && !e.defaultPrevented) {
    if (state().busy) {
      e.preventDefault()
      void ctl('cancel-restore')
      return
    }
    if (!document.querySelector('[role="alertdialog"]')) void close()
  }
  if (e.key === 'F5' || (e.ctrlKey && ['r', 'p', 'f', '+', '-', '=', '0'].includes(e.key)))
    e.preventDefault()
})
function Panel() {
  const route = useUI((s) => s.route)
  useLayoutEffect(() => {
    if (!route.page) return
    const seq = route.seq
    const height = document.getElementById('menu-list')?.scrollHeight ?? 0
    void api('reveal', { seq, height: height + 2 })
      .then(() => {
        if (route.page === 'launcher') {
          const focus = () => document.querySelector<HTMLInputElement>('#search')?.focus()
          focus()
          requestAnimationFrame(() => {
            focus()
            requestAnimationFrame(() => void api('painted', { seq }))
          })
        }
      })
      .catch(toast)
  }, [route])
  useEffect(() => {
    if (route.page) document.documentElement.dataset.surface = route.page
  }, [route])
  if (!route.page) return null
  return (
    <div className={'surface ' + route.page} key={route.seq}>
      {route.page === 'launcher' ? <Launcher /> : route.page === 'menu' ? <Menu /> : <Center />}
      <Status />
    </div>
  )
}
function Root() {
  return dock ? <Dock /> : <Panel />
}
function page(route: Route) {
  if (route.page && route.seq >= state().route.seq) set({ route, message: '' })
}
async function init() {
  await listen<string | null>('frost', ({ payload }) => {
    if (payload) document.documentElement.style.setProperty('--frost', 'url(' + payload + ')')
  })
  await listen<Snapshot>('profile', ({ payload }) => {
    theme(payload)
    set({ data: payload })
  })
  if (dock) {
    await listen('reload-icons', resetIcons)
    await listen<Desktop>('desktop', ({ payload }) => {
      retainDockIcons(payload.groups)
      set({ desk: payload })
    })
  } else {
    await listen<Snapshot['stage']>('stage-state', ({ payload }) =>
      set((s) => ({ data: { ...s.data, stage: payload } })),
    )
    await listen('editor-leave', () => window.dispatchEvent(new Event('editor-leave')))
    await listen<string>('switch-space', ({ payload }) => {
      if (!state().busy) void begin(payload)
    })
    await listen<Route>('page', ({ payload }) => page(payload))
    await listen('hidden', () => {
      document.documentElement.style.removeProperty('--frost')
      set((s) => ({ route: { ...s.route, page: '' }, message: '', plan: null, report: null }))
      trimIcons()
    })
    await listen<Monitor[]>('displays', ({ payload }) =>
      set((s) => ({ data: { ...s.data, screens: payload } })),
    )
  }
  const data = await api<Snapshot>('snapshot')
  theme(data)
  set({ data })
  if (dock) {
    const desk = await api<Desktop>('ready')
    retainDockIcons(desk.groups)
    set({ desk })
  } else {
    const initial = await api<{ page: Route; pending: string | null }>('ready')
    page(initial.page)
    if (initial.pending) void begin(initial.pending)
  }
  createRoot(document.getElementById('root')!).render(<Root />)
}
void init().catch((e) => {
  document.body.textContent = 'Aether · ' + String(e)
})
