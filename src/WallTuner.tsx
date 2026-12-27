import { useEffect, useRef, useState } from 'react'
import { ChevronLeft, Check, RotateCcw, SlidersHorizontal, Search, Palette, X } from 'lucide-react'
import { api } from './bridge'
import { listen } from '@tauri-apps/api/event'
import { Switch } from './common'
import './tune.css'

type Setting = string | number | boolean
type Values = Record<string, Setting>
type Field = {
  key: string
  label: string
  kind: string
  initial: Setting
  min: number
  max: number
  step: number
  condition: string
  options: { label: string; value: Setting }[]
}
type Panel = {
  id: string
  name: string
  fields: Field[]
  values: Values
  active: boolean
  unsupported: number
  state: string
  synced: number
  ignored: number
}
const labels: Record<string, string> = {
  background_color: '背景色',
  accent_color: '强调色',
  scheme_color: '主题色',
  color: '颜色',
  style: '样式',
  count: '数量',
  glow: '辉光',
  large: '大',
  small: '小',
  medium: '中',
  speed: '速度',
  volume: '音量',
  size: '大小',
  opacity: '不透明度',
  brightness: '亮度',
  contrast: '对比度',
  enabled: '启用',
  rate: '速率',
  saturation: '饱和度',
  position: '位置',
  intensity: '强度',
  direction: '方向',
  audio_response: '音频响应',
  quality: '质量',
  animation_speed: '动画速度',
}
function label(s: string) {
  const t = s.replace(/<[^>]*>/g, '').trim()
  if (t.startsWith('ui_browse_properties_')) {
    const key = t.slice('ui_browse_properties_'.length)
    return Object.hasOwn(labels, key) ? labels[key] : key.replaceAll('_', ' ')
  }
  return /[\u4e00-\u9fff]/.test(t) ? t.replace(/\s*\/\s*[a-zA-Z].*$/, '') : t
}
// Interpret common project dependencies as data. Never evaluate project JS.
function matches(rule: string, values: Values): boolean {
  if (!rule) return true
  try {
    const tokens =
      rule.match(
        /'[^']*'|"[^"]*"|={2,3}|!={1,2}|[<>]=?|\|\||&&|[!()]|-?\d+(?:\.\d+)?|[\w\u0080-\uffff]+(?:\.value)?|\S/g,
      ) ?? []
    let i = 0
    const peek = () => tokens[i]
    const get = () => tokens[i++]
    function atom(): Setting {
      const t = get()
      if (t === '!') return !atom()
      if (t === '(') {
        const result = or()
        if (get() !== ')') throw Error()
        return result
      }
      if (/^['"]/.test(t)) return t.slice(1, -1)
      if (t === 'true' || t === 'false') return t === 'true'
      if (Number.isFinite(Number(t))) return Number(t)
      const key = t.replace(/\.value$/, '')
      if (!Object.hasOwn(values, key)) throw Error()
      return values[key]
    }
    function comp(): boolean {
      const a = atom(),
        op = peek()
      if (!['==', '===', '!=', '!==', '<', '>', '>=', '<='].includes(op)) return Boolean(a)
      get()
      const b = atom()
      if (op === '==' || op === '===') return String(a) === String(b)
      if (op === '!=' || op === '!==') return String(a) !== String(b)
      const x = Number(a),
        y = Number(b)
      return op === '<' ? x < y : op === '>' ? x > y : op === '<=' ? x <= y : x >= y
    }
    function and() {
      let a = comp()
      while (peek() === '&&') {
        get()
        a = comp() && a
      }
      return a
    }
    function or(): boolean {
      let a = and()
      while (peek() === '||') {
        get()
        a = and() || a
      }
      return a
    }
    const pass = or()
    return i === tokens.length ? pass : true
  } catch {
    return true
  }
}
const toColor = (v: Setting) =>
  '#' +
  String(v)
    .split(' ')
    .map((x) =>
      Math.round(Number(x) * 255)
        .toString(16)
        .padStart(2, '0'),
    )
    .join('')
const fromColor = (s: string) => [1, 3, 5].map((n) => parseInt(s.slice(n, n + 2), 16) / 255).join(' ')
function Range({
  field: f,
  value,
  edit,
  title,
}: {
  field: Field
  value: number
  edit: (v: number) => void
  title: string
}) {
  const [raw, set] = useState(String(value))
  useEffect(() => set(String(value)), [value])
  function commit() {
    const x = Number(raw)
    if (!raw.trim() || !Number.isFinite(x)) {
      set(String(value))
      return
    }
    const bounded = Math.min(f.max, Math.max(f.min, x))
    const n =
      bounded === f.max
        ? f.max
        : Math.min(f.max, Number((f.min + Math.round((bounded - f.min) / f.step) * f.step).toFixed(9)))
    set(String(n))
    if (value !== n) edit(n)
  }
  return (
    <div className="tune-range">
      <input
        aria-label={title}
        type="range"
        min={f.min}
        max={f.max}
        step={f.step}
        value={value}
        onChange={(e) => edit(Number(e.target.value))}
      />
      <input
        aria-label={title + '数值'}
        type="number"
        min={f.min}
        max={f.max}
        step={f.step}
        value={raw}
        onChange={(e) => set(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === 'Enter') e.currentTarget.blur()
        }}
      />
    </div>
  )
}
export default function WallTuner({ back }: { back: () => void }) {
  const [panel, set] = useState<Panel | null>(null)
  const [values, update] = useState<Values>({})
  const [query, search] = useState('')
  const [status, note] = useState('')
  const [error, fail] = useState('')
  const [reset, ask] = useState(false)
  const following = panel?.state === 'matched' || panel?.state === 'defaults'
  const [saving, save] = useState(false)
  const [only, modified] = useState(false)
  const pending = useRef<Values>({})
  const locked = useRef(false)
  const timer = useRef<number | undefined>(undefined)
  const dialog = useRef<HTMLDivElement>(null)
  const defaults = (p: Panel) =>
    Object.fromEntries(p.fields.filter((f) => f.kind !== 'group').map((f) => [f.key, f.initial]))
  useEffect(() => {
    let alive = true
    let queued: number | undefined
    const reload = () => {
      if (!alive) return
      if (locked.current || Object.keys(pending.current).length) {
        queued = window.setTimeout(reload, 250)
        return
      }
      void api<Panel>('wall_parameters')
        .then((p) => {
          if (!alive) return
          if (locked.current || Object.keys(pending.current).length) {
            queued = window.setTimeout(reload, 250)
            return
          }
          set(p)
          if (p.state === 'matched' || p.state === 'defaults') modified(false)
          update({ ...defaults(p), ...p.values })
          note('')
        })
        .catch((e) => {
          if (alive) fail(String(e))
        })
    }
    const off = listen('wall-synced', reload)
    reload()
    return () => {
      alive = false
      window.clearTimeout(queued)
      void off.then((remove) => remove())
    }
  }, [])
  useEffect(() => {
    const handle = (e: KeyboardEvent) => {
      if (e.isComposing) return
      if (e.key === 'Escape') {
        e.stopImmediatePropagation()
        e.preventDefault()
        if (reset) ask(false)
        else if (!locked.current && !Object.keys(pending.current).length) back()
      }
      if (e.key === 'Tab' && dialog.current) {
        const fields = dialog.current.querySelectorAll<HTMLElement>(
          reset ? '.tune-confirm button' : 'button:enabled, input:enabled, select:enabled',
        )
        const a = fields[0],
          b = fields[fields.length - 1]
        if (
          a &&
          (!dialog.current.contains(document.activeElement) ||
            (!e.shiftKey && document.activeElement === b) ||
            (e.shiftKey && document.activeElement === a))
        ) {
          e.preventDefault()
          ;(e.shiftKey ? b : a).focus()
        }
      }
    }
    window.addEventListener('keydown', handle, true)
    return () => window.removeEventListener('keydown', handle, true)
  }, [back, reset])
  async function send(all = false) {
    if (!panel || locked.current) return
    locked.current = true
    save(true)
    fail('')
    const patch = pending.current
    pending.current = {}
    try {
      const active = await api<boolean>('wall_adjust', { id: panel.id, patch, reset: all })
      note(active ? '已提交到引擎并保存' : '已保存，播放时生效')
      if (all) update(defaults(panel))
    } catch (e) {
      fail(String(e))
      try {
        const latest = await api<Panel>('wall_parameters')
        if (latest.id === panel.id) update({ ...defaults(latest), ...latest.values, ...pending.current })
      } catch {}
    } finally {
      locked.current = false
      if (Object.keys(pending.current).length) void send()
      else save(false)
    }
  }
  function edit(f: Field, v: Setting) {
    update((old) => ({ ...old, [f.key]: v }))
    pending.current[f.key] = v
    save(true)
    if (timer.current === undefined) {
      timer.current = window.setTimeout(
        () => {
          timer.current = undefined
          if (Object.keys(pending.current).length) void send()
        },
        f.kind === 'bool' || f.kind === 'combo' ? 0 : 150,
      )
    }
  }
  const changed = (f: Field) => f.kind !== 'group' && values[f.key] !== f.initial
  const count = panel?.fields.filter(changed).length ?? 0
  const filtered =
    panel?.fields.filter(
      (f) =>
        matches(f.condition, values) &&
        (!only || changed(f)) &&
        (!query ||
          [f.key, f.label, label(f.label)].join(' ').toLowerCase().includes(query.trim().toLowerCase())),
    ) ?? []
  const total = panel?.fields.filter((f) => f.kind !== 'group').length ?? 0
  return (
    <div
      className="shade tune-shade"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget && !reset && !saving) back()
      }}
    >
      <div className="wall-tuner" ref={dialog} role="dialog" aria-modal="true" aria-label="壁纸参数">
        <header>
          <button className="icon-btn" aria-label="返回" disabled={saving} onClick={back}>
            <ChevronLeft size={18} />
          </button>
          <SlidersHorizontal className="accent" size={19} />
          <h2>壁纸参数</h2>
          <span className="grow" />
          {!following && (
            <button className="btn small" disabled={!count || saving} onClick={() => ask(true)}>
              <RotateCcw size={14} />
              全部重置
            </button>
          )}
        </header>
        <div className="tune-info">
          <div className="grow truncate">
            <b>{panel?.name || '读取项目…'}</b>
            <small>
              {panel?.active
                ? following
                  ? '正在播放 · 自动同步'
                  : '正在播放 · 实时调节'
                : '下次播放时生效'}
              　{total} 项参数
            </small>
          </div>
          {!following && (
            <button className="btn small" aria-pressed={only} onClick={() => modified(!only)}>
              已调整 {count}
            </button>
          )}
          <label>
            <Search size={15} />
            <input
              aria-label="搜索参数"
              placeholder="搜索参数"
              value={query}
              onChange={(e) => search(e.target.value)}
            />
            {query && (
              <button aria-label="清空" onClick={() => search('')}>
                <X size={14} />
              </button>
            )}
          </label>
        </div>
        {panel && (
          <div className="tune-sync">
            <div>
              <strong>
                {following
                  ? '正在跟随 Wallpaper Engine'
                  : panel.state === 'other'
                    ? 'Wallpaper Engine 使用了另一张壁纸'
                    : panel.state === 'multiple'
                      ? '多个显示器配置不同'
                      : '未读取到 Wallpaper 配置'}
              </strong>
              <small>
                {following
                  ? '已读取 ' + panel.synced + ' 项设置，请在 Wallpaper Engine 调节，保存后自动更新。'
                  : panel.state === 'other'
                    ? '可在「更换背景」选择「使用 Wallpaper 当前壁纸」。'
                    : '暂时保留已有参数。'}
                {panel.ignored > 0 ? ' 另有 ' + panel.ignored + ' 项不支持。' : ''}
              </small>
            </div>
          </div>
        )}
        <div className="tune-fields">
          <div inert={!!following}>
            {filtered.map((f) => {
              const value = values[f.key],
                title = label(f.label) || f.key
              if (f.kind === 'group') return <h3 key={f.key}>{title}</h3>
              const change = (next: Setting) => edit(f, next)
              return (
                <div className="tune-row" data-param={f.key} key={f.key}>
                  <span className="tune-name" title={f.label}>
                    {title}
                  </span>
                  {f.kind === 'bool' ? (
                    <Switch label={title} value={Boolean(value)} onChange={change} />
                  ) : f.kind === 'slider' ? (
                    <Range title={title} field={f} value={Number(value)} edit={change} />
                  ) : f.kind === 'combo' ? (
                    <select
                      aria-label={title}
                      value={f.options.findIndex((o) => o.value === value)}
                      onChange={(e) => change(f.options[Number(e.target.value)].value)}
                    >
                      {f.options.map((o, i) => (
                        <option value={i} key={i}>
                          {label(o.label) || String(o.value)}
                        </option>
                      ))}
                    </select>
                  ) : f.kind === 'color' ? (
                    <label className="tune-color">
                      <Palette size={14} />
                      {toColor(value).toUpperCase()}
                      <input
                        aria-label={title}
                        type="color"
                        value={toColor(value)}
                        onChange={(e) => change(fromColor(e.target.value))}
                      />
                    </label>
                  ) : (
                    <input
                      aria-label={title}
                      type="text"
                      maxLength={150}
                      value={String(value)}
                      onChange={(e) => change(e.target.value)}
                    />
                  )}
                  <button
                    className="icon-btn tune-clear"
                    aria-label={'还原' + title}
                    title="恢复跟随值或作者默认值"
                    disabled={!changed(f)}
                    onClick={() => change(f.initial)}
                  >
                    <RotateCcw size={14} />
                  </button>
                </div>
              )
            })}
            {!filtered.length && panel && (
              <p>{!total ? '这张壁纸没有支持的可调参数。' : '没有符合筛选条件的参数。'}</p>
            )}
          </div>
        </div>
        <footer role="status" className={error ? 'problem' : ''}>
          {error ||
            (saving
              ? '正在保存…'
              : status ||
                (following
                  ? '使用原软件已保存的值，不写回原软件。'
                  : '只影响 Aether 桌面，按壁纸自动保存'))}
          {!!panel?.unsupported && <small>另有 {panel.unsupported} 项需在引擎中调整</small>}
          <span className="grow" />
          <button className="btn primary" disabled={saving} onClick={back}>
            <Check size={15} />
            完成
          </button>
        </footer>
        {reset && (
          <div className="shade tune-confirm">
            <div className="dialog">
              <h2>清除这张壁纸的本地调整？</h2>
              <p>
                将清除 Aether 中这张壁纸的 {count} 项本地修改，优先使用 Wallpaper
                已保存的参数，其余恢复作者默认值。
              </p>
              <div>
                <button className="btn" autoFocus onClick={() => ask(false)}>
                  取消
                </button>
                <button
                  className="btn primary"
                  onClick={() => {
                    ask(false)
                    void send(true)
                  }}
                >
                  确认重置
                </button>
              </div>
            </div>
          </div>
        )}
      </div>
    </div>
  )
}
