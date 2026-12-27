import { ProgramPicker } from './ProgramPicker'
import { useEffect, useRef, useState, type CSSProperties, type PointerEvent } from 'react'
import {
  ArrowLeft,
  Check,
  Columns2,
  Grip,
  Maximize2,
  Monitor,
  PanelLeft,
  PanelRight,
  Plus,
  RotateCcw,
  Save,
  Trash2,
  ChevronUp,
  ChevronDown,
  Square,
  Undo2,
  Redo2,
  AppWindow,
  LayoutGrid,
} from 'lucide-react'
import { KeyRecorder } from './KeyRecorder'
import {
  windows,
  binding,
  api,
  useUI,
  toast,
  type Win,
  type Space,
  type Rect,
  type Monitor as Screen,
} from './bridge'
import { Icon, Switch, Confirm } from './common'

type Row = { source: number | null; win: Win }
type Session = { base: Space | null; draft: Space }
const clamp = (v: number, a: number, b: number) => Math.round(Math.max(a, Math.min(v, b)))
const same = (a: Screen, b: Screen) => (a.device && b.device ? a.device === b.device : a.id === b.id)
const fit = (r: Rect, s: Rect): Rect => {
  const w = clamp(r.w, Math.min(180, s.w), s.w),
    h = clamp(r.h, Math.min(120, s.h), s.h)
  return { w, h, x: clamp(r.x, s.x, s.x + s.w - w), y: clamp(r.y, s.y, s.y + s.h - h) }
}
function remap(r: Rect, old: Rect, s: Rect): Rect {
  return fit(
    {
      x: s.x + ((r.x - old.x) * s.w) / old.w,
      y: s.y + ((r.y - old.y) * s.h) / old.h,
      w: (r.w * s.w) / old.w,
      h: (r.h * s.h) / old.h,
    },
    s,
  )
}
export function Shortcut({
  value,
  onChange,
}: {
  value: Space
  onChange: (key: Pick<Space, 'shortcut' | 'directKey'>) => void
}) {
  const profile = useUI((s) => s.data.profile)
  const used = profile.spaces.filter((s) => s.id !== value.id).map(binding)
  used.push(profile.settings.hotkey, profile.settings.switchKey, profile.settings.fallback)
  return (
    <div className="space-shortcut">
      <select
        aria-label="工作空间快捷键"
        value={value.directKey ? 'custom' : value.shortcut}
        onChange={(e) => onChange({ shortcut: +e.target.value, directKey: '' })}
      >
        <option value={0}>不绑定</option>
        {Array.from({ length: 9 }, (_, i) => i + 1).map((n) => {
          const taken = used.includes('Ctrl+Alt+' + n)
          return (
            <option key={n} value={n} disabled={taken}>
              Ctrl + Alt + {n}
              {taken ? ' · 已用' : ''}
            </option>
          )
        })}
        {value.directKey && <option value="custom">{value.directKey}</option>}
      </select>
      <KeyRecorder
        label="自定义直接切换键"
        value=""
        onSave={async (key) => onChange({ shortcut: 0, directKey: key })}
      />
    </div>
  )
}
export function Studio({ session, back }: { session: Session; back: () => void }) {
  const screens = useUI((s) => s.data.screens)
  const [draft, update] = useState(session.draft)
  useEffect(() => {
    useUI.setState({ message: '' })
  }, [])
  const submitButton = useRef<HTMLButtonElement>(null)
  const seq = useUI((s) => s.route.seq)
  const [picker, pick] = useState<Win[] | null>(null)
  const [rows, setRows] = useState<Row[]>(() =>
    draft.windows.map((win, i) => {
      const screen = screens.find((s) => same(s, win.screen))
      if (
        screen &&
        (screen.id !== win.screen.id || JSON.stringify(screen.work) !== JSON.stringify(win.screen.work))
      ) {
        win = { ...win, screen, rect: remap(win.rect, win.screen.work, screen.work) }
      }
      return { source: session.base ? i : null, win }
    }),
  )
  type Step = { rows: Row[]; active: number }
  const history = useRef<{ past: Step[]; future: Step[] }>({ past: [], future: [] })
  const [active, choose] = useState(0),
    [saving, save] = useState(false),
    [confirm, ask] = useState(false)
  const current = rows[active].win
  const screen = current.screen
  const a = screen.work
  const connected = screens.findIndex((s) => same(s, screen))
  const board = useRef<HTMLDivElement>(null)
  const drag = useRef<{
    index: number
    x: number
    y: number
    sizing: boolean
    rect: Rect
    moved: boolean
  } | null>(null)
  const changed =
    draft !== session.draft ||
    rows.length !== session.draft.windows.length ||
    rows.some((r, i) => r.win !== session.draft.windows[i])
  const guarded = changed || !session.base
  useEffect(() => {
    if (!guarded) return
    void api('editing', { seq, active: true })
    const warn = (e: Event) => {
      e.preventDefault()
      if (!document.querySelector('[role="alertdialog"]')) ask(true)
    }
    window.addEventListener('editor-leave', warn)
    return () => {
      window.removeEventListener('editor-leave', warn)
      void api('editing', { seq, active: false })
    }
  }, [guarded, seq])
  function write(value: Row[] | ((all: Row[]) => Row[])) {
    if (!drag.current?.moved) {
      history.current.past = [...history.current.past.slice(-39), { rows, active }]
      history.current.future = []
    }
    if (drag.current) drag.current.moved = true
    setRows(value)
  }
  function travel(undo: boolean) {
    const { past, future } = history.current
    const prev = (undo ? past : future).pop()
    if (!prev) return
    const dest = undo ? future : past
    dest.push({ rows, active })
    setRows(prev.rows)
    choose(prev.active)
  }
  useEffect(() => {
    document.querySelector('.studio-scroll [aria-pressed="true"]')?.scrollIntoView({ block: 'nearest' })
  }, [active])
  async function addLive() {
    try {
      const live = await windows()
      pick(
        live.filter(
          (w) =>
            !rows.some((r) => r.win.hwnd === w.hwnd && r.win.born === w.born && r.win.pid === w.pid),
        ),
      )
    } catch (e) {
      toast(e)
    }
  }
  function leave() {
    if (changed || !session.base) ask(true)
    else back()
  }
  useEffect(() => {
    function key(e: KeyboardEvent) {
      if (e.defaultPrevented || e.isComposing || saving) return
      if (e.key === 'Escape') {
        e.preventDefault()
        if (picker) pick(null)
        else if (confirm) ask(false)
        else leave()
        return
      }
      if (document.querySelector('[role="alertdialog"]')) return
      if (e.ctrlKey && e.code === 'KeyS') {
        e.preventDefault()
        if (e.target instanceof HTMLInputElement) e.target.blur()
        requestAnimationFrame(() => submitButton.current?.click())
        return
      }
      if (e.target instanceof HTMLInputElement || e.target instanceof HTMLSelectElement) return
      if (e.ctrlKey && ['KeyZ', 'KeyY'].includes(e.code)) {
        e.preventDefault()
        travel(e.code === 'KeyZ' && !e.shiftKey)
        return
      }
      if (e.key.startsWith('Arrow') && !e.altKey && !e.metaKey) {
        e.preventDefault()
        const step = e.shiftKey ? 10 : 1
        const dx = e.key === 'ArrowLeft' ? -step : e.key === 'ArrowRight' ? step : 0
        const dy = e.key === 'ArrowUp' ? -step : e.key === 'ArrowDown' ? step : 0
        const r = current.rect
        position(e.ctrlKey ? { ...r, w: r.w + dx, h: r.h + dy } : { ...r, x: r.x + dx, y: r.y + dy })
      }
    }
    document.addEventListener('keydown', key)
    return () => document.removeEventListener('keydown', key)
  })
  function setWindow(index: number, fn: (w: Win) => Win) {
    write((all) => all.map((r, i) => (i === index ? { ...r, win: fn(r.win) } : r)))
  }
  function position(r: Rect, index = active) {
    setWindow(index, (w) => ({ ...w, maximized: false, minimized: false, rect: fit(r, w.screen.work) }))
  }
  function changeScreen(index: number) {
    const next = screens[index]
    if (next)
      setWindow(active, (w) => ({ ...w, screen: next, rect: remap(w.rect, w.screen.work, next.work) }))
  }
  function start(e: PointerEvent, index: number, sizing: boolean) {
    if (e.button !== 0) return
    e.stopPropagation()
    const v = rows[index].win
    choose(index)
    const rect = v.maximized && sizing ? a : v.rect
    board.current?.setPointerCapture(e.pointerId)
    drag.current = { index, x: e.clientX, y: e.clientY, sizing, rect, moved: false }
  }
  function move(e: PointerEvent) {
    const d = drag.current,
      rect = board.current?.getBoundingClientRect()
    if (!d || !rect || rect.width < 1 || rect.height < 1) return
    const dx = ((e.clientX - d.x) * a.w) / rect.width,
      dy = ((e.clientY - d.y) * a.h) / rect.height
    if (!d.moved && Math.abs(dx) + Math.abs(dy) < 4) return
    const r = d.rect
    if (d.sizing)
      position(
        { ...r, w: Math.min(r.w + dx, a.x + a.w - r.x), h: Math.min(r.h + dy, a.y + a.h - r.y) },
        d.index,
      )
    else position({ ...r, x: r.x + dx, y: r.y + dy }, d.index)
  }
  function split(grid = false) {
    const indexes = rows.map((r, i) => (same(r.win.screen, screen) ? i : -1)).filter((i) => i >= 0)
    write((all) =>
      all.map((r, i) => {
        const j = indexes.indexOf(i)
        if (j === -1) return r
        const cols = grid ? Math.ceil(Math.sqrt(indexes.length)) : indexes.length
        const lines = Math.ceil(indexes.length / cols),
          line = Math.floor(j / cols)
        const n = Math.min(cols, indexes.length - line * cols)
        const left = Math.round(((j % cols) * a.w) / n),
          right = Math.round((((j % cols) + 1) * a.w) / n)
        const y = Math.round((line * a.h) / lines),
          bottom = Math.round(((line + 1) * a.h) / lines)
        return {
          ...r,
          win: {
            ...r.win,
            maximized: false,
            minimized: false,
            rect: { x: a.x + left, y: a.y + y, w: right - left, h: bottom - y },
          },
        }
      }),
    )
  }
  function reorder(delta: number) {
    const j = active + delta
    if (j < 0 || j >= rows.length) return
    const next = rows.slice()
    next.splice(j, 0, ...next.splice(active, 1))
    write(next)
    choose(j)
  }
  const [program, showProgram] = useState(false)
  function add(win: Win) {
    if (rows.some((r) => r.win.app.path.toLowerCase() === win.app.path.toLowerCase())) {
      toast('程序已在列表中，多窗口请添加现有窗口')
      return
    }
    write([...rows, { source: null, win }])
    choose(rows.length)
  }
  async function submit() {
    if (!draft.name.trim() || saving) return
    save(true)
    try {
      await api('save_layout', {
        base: session.base,
        draft: { ...draft, name: draft.name.trim(), windows: rows.map((r) => r.win) },
        sources: rows.map((r) => r.source),
      })
      back()
      toast('已保存布局，当前窗口保持原位')
    } catch (e) {
      toast(e)
    } finally {
      save(false)
    }
  }
  const onScreen = rows.filter((r) => same(r.win.screen, screen)).length
  const half = Math.floor(a.w / 2)
  return (
    <div className="studio" style={{ '--space': draft.color } as CSSProperties}>
      <div className="editor-heading">
        <button title="返回" className="icon-btn" onClick={leave}>
          <ArrowLeft size={18} />
        </button>
        <h1>布局编辑</h1>
        <span className="grow" />
        <button
          className="icon-btn"
          title="撤销布局编辑 · Ctrl+Z"
          aria-label="撤销布局编辑"
          disabled={!history.current.past.length}
          onClick={() => travel(true)}
        >
          <Undo2 size={16} />
        </button>
        <button
          className="icon-btn"
          title="重做布局编辑 · Ctrl+Y"
          aria-label="重做布局编辑"
          disabled={!history.current.future.length}
          onClick={() => travel(false)}
        >
          <Redo2 size={16} />
        </button>
        <button
          className="icon-btn"
          title="还原本次修改"
          disabled={!changed}
          onClick={() => {
            write(session.draft.windows.map((win, i) => ({ source: session.base ? i : null, win })))
            choose(0)
            update(session.draft)
          }}
        >
          <RotateCcw size={16} />
        </button>
        <button
          ref={submitButton}
          className="btn primary"
          title="保存更改 · Ctrl+S"
          disabled={!draft.name.trim() || saving}
          onClick={submit}
        >
          <Save size={15} />
          保存更改
        </button>
      </div>
      <div className="studio-meta">
        <input
          className="field"
          aria-label="工作空间名称"
          value={draft.name}
          onChange={(e) => update({ ...draft, name: e.target.value })}
          maxLength={36}
          placeholder="工作空间名称"
        />
        <Shortcut value={draft} onChange={(key) => update({ ...draft, ...key })} />
        <span>专注模式</span>
        <Switch value={draft.quiet} label="专注模式" onChange={(quiet) => update({ ...draft, quiet })} />
      </div>
      <div className="studio-grid">
        <section>
          <div className="studio-caption">
            <Monitor size={16} />
            {connected < 0 ? '原屏幕已断开' : '屏幕 ' + (connected + 1)}
            <span className="grow" />
            {a.w} × {a.h}
          </div>
          <div className="stage-holder">
            <div
              ref={board}
              className="stage"
              style={{ aspectRatio: a.w + '/' + a.h, width: 'min(100%, ' + (a.w / a.h) * 100 + 'cqh)' }}
              onPointerMove={move}
              onPointerUp={() => (drag.current = null)}
              onPointerCancel={() => (drag.current = null)}
              onLostPointerCapture={() => (drag.current = null)}
            >
              {rows.map(({ win }, i) => {
                if (!same(win.screen, screen)) return null
                const r = win.maximized ? a : win.rect
                return (
                  <div
                    key={i}
                    className={
                      'block-win ' + (i === active ? 'selected ' : '') + (win.minimized ? 'min' : '')
                    }
                    style={{
                      left: ((r.x - a.x) / a.w) * 100 + '%',
                      top: ((r.y - a.y) / a.h) * 100 + '%',
                      width: (r.w / a.w) * 100 + '%',
                      height: (r.h / a.h) * 100 + '%',
                      zIndex: i === active ? rows.length + 1 : rows.length - i,
                    }}
                    title={win.title}
                    onPointerDown={(e) => start(e, i, false)}
                  >
                    <div className="frame-top">
                      <i />
                      {win.app.name}
                    </div>
                    <Icon path={win.app.path} size={25} />
                    {i === active && (
                      <button className="grip" title="拖动缩放" onPointerDown={(e) => start(e, i, true)}>
                        <Grip size={13} />
                      </button>
                    )}
                  </div>
                )
              })}
            </div>
          </div>
          <div className="snap-tools">
            <button title="左半屏" onClick={() => position({ ...a, w: half })}>
              <PanelLeft />
              左半屏
            </button>
            <button title="右半屏" onClick={() => position({ ...a, x: a.x + half, w: a.w - half })}>
              <PanelRight />
              右半屏
            </button>
            <button
              title="平均分配当前屏幕"
              onClick={() => split()}
              disabled={onScreen < 2 || a.w / onScreen < 180}
            >
              <Columns2 />
              均分
            </button>
            <button
              title="按网格平铺当前屏幕"
              onClick={() => split(true)}
              disabled={
                onScreen < 3 ||
                a.w / Math.ceil(Math.sqrt(onScreen)) < 180 ||
                a.h / Math.ceil(onScreen / Math.ceil(Math.sqrt(onScreen))) < 120
              }
            >
              <LayoutGrid />
              平铺
            </button>
            <button
              title="最大化"
              onClick={() => setWindow(active, (w) => ({ ...w, maximized: true, minimized: false }))}
            >
              <Maximize2 />
              最大化
            </button>
          </div>
        </section>
        <section className="studio-list">
          <div className="studio-caption">
            <b>窗口 · {rows.length}</b>
            <span className="grow" />
            <button
              title="添加现有窗口"
              aria-label="添加现有窗口"
              className="textbtn"
              disabled={rows.length >= 64}
              onClick={addLive}
            >
              <AppWindow size={14} /> 窗口
            </button>
            <button
              title="添加程序"
              aria-label="添加程序"
              className="textbtn"
              disabled={rows.length >= 64}
              onClick={() => showProgram(true)}
            >
              <Plus size={14} />
              程序
            </button>
          </div>
          <div className="studio-scroll">
            {rows.map(({ win }, i) => (
              <button key={i} title={win.title} onClick={() => choose(i)} aria-pressed={active === i}>
                <Icon path={win.app.path} size={24} />
                <span className="min-w-0 grow">
                  <b className="truncate block">{win.title}</b>
                  <small>
                    {win.minimized
                      ? '最小化'
                      : win.maximized
                        ? '最大化'
                        : win.rect.w + ' × ' + win.rect.h}
                  </small>
                </span>
                {active === i && <Check size={14} />}
              </button>
            ))}
          </div>
          <div className="flex gap-1 items-center">
            <button className="icon-btn" disabled={!active} title="上移" onClick={() => reorder(-1)}>
              <ChevronUp size={16} />
            </button>
            <button
              className="icon-btn"
              disabled={active === rows.length - 1}
              title="下移"
              onClick={() => reorder(1)}
            >
              <ChevronDown size={16} />
            </button>
            <span className="grow" />
            <button
              className="icon-btn"
              disabled={rows.length < 2}
              title="从布局移除"
              onClick={() => {
                write(rows.filter((_, i) => i !== active))
                choose(Math.max(0, active - 1))
              }}
            >
              <Trash2 size={15} />
            </button>
          </div>
        </section>
      </div>
      <div className="geom-fields">
        <label>
          显示器
          <select
            aria-label="目标显示器"
            value={connected}
            onChange={(e) => changeScreen(+e.target.value)}
          >
            {connected < 0 && <option value="-1">已断开</option>}
            {screens.map((s, i) => (
              <option value={i} key={s.id}>
                {i + 1} · {s.bounds.w} × {s.bounds.h}
              </option>
            ))}
          </select>
        </label>
        {(['x', 'y', 'w', 'h'] as const).map((k, i) => (
          <label key={k}>
            {['X', 'Y', '宽', '高'][i]}
            <input
              className="field"
              type="number"
              key={active + '-' + current.rect[k]}
              aria-label={['横坐标', '纵坐标', '窗口宽度', '窗口高度'][i]}
              defaultValue={current.rect[k]}
              disabled={current.minimized || current.maximized}
              onKeyDown={(e) => {
                if (e.key === 'Enter') e.currentTarget.blur()
              }}
              onBlur={(e) => {
                if (
                  e.target.value !== '' &&
                  Number.isFinite(+e.target.value) &&
                  +e.target.value !== current.rect[k]
                )
                  position({ ...current.rect, [k]: +e.target.value })
                e.target.value = String(current.rect[k])
              }}
            />
          </label>
        ))}
        <label>
          窗口状态
          <select
            aria-label="窗口状态"
            value={current.minimized ? 'min' : current.maximized ? 'max' : 'normal'}
            onChange={(e) => {
              const v = e.target.value
              setWindow(active, (w) => ({ ...w, minimized: v === 'min', maximized: v === 'max' }))
            }}
          >
            <option value="normal">普通</option>
            <option value="max">最大化</option>
            <option value="min">最小化</option>
          </select>
        </label>
      </div>
      <p className="detail-line">
        <Square size={13} />
        拖动移动，右下角缩放。方向键微调，Shift 加速，Ctrl 调尺寸。恢复时应用。
      </p>
      {program && <ProgramPicker close={() => showProgram(false)} done={add} />}
      {picker && (
        <div
          className="shade"
          onMouseDown={(e) => {
            if (e.target === e.currentTarget) pick(null)
          }}
        >
          <div className="dialog" role="alertdialog" aria-label="添加现有窗口">
            <h2>添加现有窗口</h2>
            <div className="win-scroll">
              {!picker.length && <div className="empty">没有其他可添加的窗口</div>}
              {picker.map((win) => (
                <button
                  className="window-item"
                  key={win.hwnd}
                  onClick={() => {
                    write([...rows, { source: null, win }])
                    choose(rows.length)
                    pick(null)
                  }}
                >
                  <Icon path={win.app.path} />
                  <span className="min-w-0 grow">
                    <b className="block truncate">{win.title}</b>
                    <small>
                      {win.app.name} · {win.rect.w} × {win.rect.h}
                    </small>
                  </span>
                  <Plus size={16} />
                </button>
              ))}
            </div>
            <div className="flex justify-end">
              <button className="btn" autoFocus onClick={() => pick(null)}>
                取消
              </button>
            </div>
          </div>
        </div>
      )}
      {confirm && (
        <Confirm
          title="放弃本次布局修改？"
          note="已保存的工作空间和当前桌面不会改变。"
          confirm="放弃修改"
          onYes={back}
          onNo={() => ask(false)}
        />
      )}
    </div>
  )
}
