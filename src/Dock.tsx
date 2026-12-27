import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type PointerEvent,
} from 'react'
import {
  Layers3,
  Settings2,
  Pin,
  PinOff,
  ChevronRight,
  ArrowUpRight,
  Minus,
  Monitor,
  Pause,
  SlidersHorizontal,
  PanelLeft,
} from 'lucide-react'
import { api, close, ctl, go, pin, state, toast, useUI, windows, type Win } from './bridge'
import { Icon } from './common'

const launching = new Set<string>()
async function dockAction(path: string, target: Win | null = null, minimize = true) {
  if (launching.has(path)) return false
  launching.add(path)
  return api('dock_action', { path, target, minimize })
    .finally(() => window.setTimeout(() => launching.delete(path), 280))
    .then(() => true)
    .catch((e) => {
      toast(e)
      return false
    })
}
let recording = false
function sampleHover() {
  if (
    recording ||
    !state().data.diagnostics ||
    state().data.profile.settings.eco ||
    !state().data.profile.settings.motion
  )
    return
  recording = true
  const frames: number[] = []
  let previous = 0
  const start = performance.now()
  function frame(t: number) {
    if (previous) frames.push(t - previous)
    else void api('timings', { key: 'hover_first_ms', samples: [performance.now() - start] })
    previous = t
    if (t - start < 175 && !state().desk.hidden) requestAnimationFrame(frame)
    else {
      recording = false
      void api('timings', { key: 'hover_frame_ms', samples: frames })
    }
  }
  requestAnimationFrame(frame)
}
export function Dock() {
  const { groups, collapsed, hidden } = useUI((s) => s.desk)
  const message = useUI((s) => s.message)
  const {
    profile: { settings: s, pins },
  } = useUI((v) => v.data)
  const scroll = useRef<HTMLDivElement>(null)
  const bar = useRef<HTMLDivElement>(null)
  const [target, setTarget] = useState(-1)
  const drag = useRef<{
    x: number
    y: number
    startScroll: number
    path: string
    index: number
    dest: number
    moved: boolean
  } | null>(null)
  const wait = useRef(0)
  const size = s.size
  // Measure the fixed hit boxes, never the transformed images. Only a few
  // icons around the cursor change, and no React render is needed per frame.
  useLayoutEffect(() => {
    const root = bar.current
    if (
      !root ||
      hidden ||
      collapsed ||
      !s.motion ||
      s.eco ||
      matchMedia('(prefers-reduced-motion: reduce)').matches
    )
      return
    const slots = Array.from(root.querySelectorAll<HTMLElement>('.slot'))
    const magnified = new Set<HTMLElement>()
    const pitch = size + 14
    const peak = Math.min(0.24, 10.5 / size)
    let frame = 0,
      cursor = 0
    const reset = (slot: HTMLElement) => {
      slot.style.removeProperty('--lens')
      magnified.delete(slot)
    }
    function clear() {
      cancelAnimationFrame(frame)
      frame = 0
      magnified.forEach(reset)
    }
    function paint() {
      frame = 0
      if (drag.current?.moved) {
        clear()
        return
      }
      const positions = slots.map((slot) => slot.getBoundingClientRect().left + pitch / 2)
      slots.forEach((slot, i) => {
        const offset = (positions[i] - cursor) / pitch
        if (Math.abs(offset) >= 2.25) {
          if (magnified.has(slot)) reset(slot)
          return
        }
        const weight = (1 + Math.cos((Math.PI * offset) / 2.25)) / 2
        const spread = offset * weight * Math.min(4, size * 0.08)
        const transform =
          'translate3d(' +
          spread.toFixed(2) +
          'px,' +
          (-3.6 * weight).toFixed(2) +
          'px,0) scale(' +
          (1 + peak * weight).toFixed(4) +
          ')'
        slot.style.setProperty('--lens', transform)
        magnified.add(slot)
      })
    }
    function schedule() {
      if (!frame) frame = requestAnimationFrame(paint)
    }
    function track(e: globalThis.PointerEvent) {
      if (e.pointerType === 'touch') return
      cursor = e.clientX
      schedule()
    }
    const list = scroll.current
    root.addEventListener('pointermove', track)
    root.addEventListener('pointerenter', track)
    root.addEventListener('pointerleave', clear)
    root.addEventListener('pointercancel', clear)
    list?.addEventListener('scroll', schedule)
    if (root.matches(':hover')) {
      const hovered = root.querySelector('.slot:hover')
      if (hovered) {
        cursor = hovered.getBoundingClientRect().left + pitch / 2
        schedule()
      }
    }
    return () => {
      root.removeEventListener('pointermove', track)
      root.removeEventListener('pointerenter', track)
      root.removeEventListener('pointerleave', clear)
      root.removeEventListener('pointercancel', clear)
      list?.removeEventListener('scroll', schedule)
      clear()
    }
  }, [groups, hidden, collapsed, size, s.motion, s.eco])
  function enter() {
    if (s.hide === 'never') return
    window.clearTimeout(wait.current)
    void api('peek', { active: true })
  }
  function leave() {
    if (s.hide === 'never') return
    window.clearTimeout(wait.current)
    wait.current = window.setTimeout(() => void api('peek', { active: false }), 430)
  }
  function move(e: PointerEvent) {
    const d = drag.current
    if (!d || (!d.moved && Math.hypot(e.clientX - d.x, e.clientY - d.y) < 6)) return
    d.moved = true
    const el = scroll.current!
    const rect = el.getBoundingClientRect()
    if (e.clientX < rect.left + 12) el.scrollLeft -= 10
    else if (e.clientX > rect.right - 12) el.scrollLeft += 10
    const dest = d.index + Math.round((e.clientX - d.x + el.scrollLeft - d.startScroll) / (size + 14))
    const pinned = d.index < pins.length
    d.dest =
      e.clientY < 0 ||
      e.clientY > window.innerHeight ||
      e.clientX < 0 ||
      e.clientX > window.innerWidth ||
      (!pinned && dest > pins.length)
        ? -1
        : Math.min(pinned ? pins.length - 1 : pins.length, Math.max(0, dest))
    setTarget(d.dest)
  }
  function end() {
    const d = drag.current
    if (d && d.dest >= 0 && (d.index !== d.dest || d.index >= pins.length)) void pin(d.path, d.dest)
    else if (d && !d.moved) void dockAction(d.path)
    drag.current = null
    setTarget(-1)
  }
  function cancelDrag() {
    drag.current = null
    setTarget(-1)
  }
  useEffect(() => {
    cancelDrag()
    window.clearTimeout(wait.current)
    if (!collapsed && !hidden && s.hide !== 'never' && !scroll.current?.parentElement?.matches(':hover'))
      leave()
    return () => window.clearTimeout(wait.current)
  }, [hidden, collapsed, s.hide])
  useEffect(() => {
    if (!hidden && !collapsed) {
      const el = scroll.current?.querySelector<HTMLElement>('[data-active="true"]')
      if (el && scroll.current) {
        const c = scroll.current
        if (
          el.offsetLeft < c.scrollLeft ||
          el.offsetLeft + el.offsetWidth > c.scrollLeft + c.clientWidth
        )
          el.scrollIntoView({ inline: 'nearest' })
      }
    }
  }, [groups, collapsed, hidden])
  if (hidden) return null
  if (collapsed)
    return (
      <div
        className="handle"
        onPointerEnter={enter}
        onPointerLeave={leave}
        onClick={enter}
        title="显示 Dock"
      >
        <span />
      </div>
    )
  return (
    <div
      ref={bar}
      className="dockbar"
      style={{ '--slot': size + 14 + 'px', '--icon': size + 'px' } as CSSProperties}
      onPointerEnter={enter}
      onPointerLeave={leave}
      onContextMenu={(e) => {
        e.preventDefault()
        void go('menu')
      }}
    >
      {message && (
        <div className="dock-error truncate" role="alert">
          {message}
        </div>
      )}
      <button
        className="slot aether"
        aria-label={s.launcher ? '超级启动器' : '设置'}
        title={s.launcher ? '超级启动器' : '设置'}
        onClick={() => go(s.launcher ? 'launcher' : 'settings')}
      >
        <img draggable={false} alt="Aether" src="/aether.svg" />
      </button>
      <i className="separator" />
      <div
        className="tasks"
        ref={scroll}
        onWheel={(e) => {
          e.currentTarget.scrollLeft += e.deltaY || e.deltaX
        }}
      >
        {groups.map(({ app, active, pinned, count }, i) => (
          <button
            className={'slot task ' + (target === i ? 'target' : '')}
            data-active={active}
            data-pinned={pinned}
            data-count={count}
            onPointerEnter={sampleHover}
            key={app.path}
            aria-label={app.name}
            title={app.name + (count > 1 ? ' · ' + count + ' 个窗口' : '') + (pinned ? ' · 已固定' : '')}
            onPointerDown={(e) => {
              if (e.button !== 0) return
              e.currentTarget.setPointerCapture(e.pointerId)
              drag.current = {
                x: e.clientX,
                y: e.clientY,
                startScroll: scroll.current!.scrollLeft,
                path: app.path,
                index: i,
                dest: -1,
                moved: false,
              }
            }}
            onPointerMove={move}
            onPointerUp={(e) => {
              if (e.button === 0) end()
            }}
            onPointerCancel={cancelDrag}
            onLostPointerCapture={cancelDrag}
            onContextMenu={(e) => {
              e.stopPropagation()
              void go('menu', app.path)
            }}
            onClick={(e) => {
              if (!e.detail) void dockAction(app.path)
            }}
          >
            <span className="iconwrap">
              <Icon path={app.path} size={size} />
            </span>
            {!!count && (
              <span className={'indicator ' + (active ? 'current' : '')}>
                {count > 1 && !active && <i />}
              </span>
            )}
          </button>
        ))}
      </div>
      <i className="separator" />
      <button
        className="slot utility"
        title={s.workspace ? '工作空间' : '工作空间已停用 · 打开设置'}
        aria-label="工作空间"
        onClick={() => go(s.workspace ? 'spaces' : 'settings')}
      >
        <Layers3 strokeWidth={1.65} size={size * 0.7} />
      </button>
      <button className="slot utility" title="设置" aria-label="设置" onClick={() => go('settings')}>
        <Settings2 strokeWidth={1.7} size={size * 0.68} />
      </button>
    </div>
  )
}
export function Menu() {
  const { path, seq } = useUI((s) => s.route),
    pins = useUI((s) => s.data.profile.pins)
  const [list, setList] = useState<Win[] | null>(null)
  const item = pins.find((v) => v.path === path)
  const pinned = !!item
  useEffect(() => {
    void windows().then((all) =>
      setList(all.filter((w) => w.app.path.toLowerCase() === path.toLowerCase())),
    )
  }, [path])
  useLayoutEffect(() => {
    if (list && state().route.page === 'menu') {
      const height = document.getElementById('menu-list')?.scrollHeight ?? 200
      void api('reveal', { seq, height: height + 3 })
    }
  }, [list, seq])
  return (
    <div id="menu-list">
      {!!path && (
        <>
          <div className="menuhead">
            <Icon path={path} size={25} />
            <b className="truncate">{item?.name || list?.[0]?.app.name || '应用'}</b>
          </div>
          {list?.map((w) => (
            <button key={w.hwnd} title={w.title} onClick={() => dockAction(path, w, false)}>
              {w.minimized ? <Minus /> : <Monitor />}
              <span className="truncate grow">{w.title}</span>
              <ChevronRight size={14} />
            </button>
          ))}
          {list?.length === 0 && pinned && (
            <button
              onClick={() => {
                void dockAction(path).then((ok) => {
                  if (ok) void close()
                })
              }}
            >
              <ArrowUpRight />
              打开应用
            </button>
          )}
          <hr />
          <button
            onClick={async () => {
              if (await pin(path, pinned ? -1 : pins.length)) await close()
            }}
          >
            {pinned ? <PinOff /> : <Pin />}
            {pinned ? '取消固定' : '固定到 Dock'}
          </button>
        </>
      )}
      {!path && (
        <button onClick={() => go('settings', 'stage')}>
          <PanelLeft />
          台前调度
        </button>
      )}
      <button onClick={() => go('settings', 'dock')}>
        <SlidersHorizontal />
        Dock 设置
      </button>
      {!path && (
        <>
          <button onClick={() => go('spaces')}>
            <Layers3 />
            工作空间
          </button>
          <button onClick={() => ctl('pause')}>
            <Pause />
            暂停桌面增强
          </button>
        </>
      )}
    </div>
  )
}
