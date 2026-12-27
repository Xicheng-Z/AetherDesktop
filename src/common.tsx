import { useEffect, useRef, useState, type ReactNode } from 'react'
import {
  AppWindow,
  BookOpen,
  CodeXml,
  Gamepad2,
  Layers3,
  Music2,
  PenTool,
  BriefcaseBusiness,
  History,
  PanelsTopLeft,
  Orbit,
  Check,
  Info,
  LoaderCircle,
  X,
} from 'lucide-react'
import { useUI, request, close, ctl } from './bridge'
export const symbols = {
  layers: Layers3,
  book: BookOpen,
  code: CodeXml,
  game: Gamepad2,
  work: BriefcaseBusiness,
  design: PenTool,
  music: Music2,
  orbit: Orbit,
  history: History,
}
export const colors = ['#46C4AC', '#5797F6', '#9D87FA', '#E578A8', '#EE9960', '#D8B84B', '#81BF68']
export function Glyph({ name, size = 19 }: { name: string; size?: number }) {
  const Icon = symbols[name as keyof typeof symbols] ?? PanelsTopLeft
  return <Icon size={size} />
}
export function Icon({ path, size = 30 }: { path: string; size?: number }) {
  const uri = useUI((s) => s.icons[path])
  useEffect(() => request(path), [path])
  return uri ? (
    <img src={uri} width={size} height={size} draggable={false} className="appicon" alt="" />
  ) : (
    <AppWindow size={size * 0.8} className="muted" />
  )
}
// One observer per scroll pane. A row releases its icon when it scrolls
// well out of view. The Dock and first launcher results never wait on this.
type Observer = {
  observer: IntersectionObserver
  callbacks: Map<Element, (visible: boolean) => void>
}
const observers = new WeakMap<Element, Observer>()
export function ListIcon({ path, size }: { path: string; size: number }) {
  const ref = useRef<HTMLSpanElement>(null)
  const [visible, show] = useState(false)
  useEffect(() => {
    const el = ref.current
    const root = el?.closest('.win-scroll,.results')
    if (!el || !root || !window.IntersectionObserver) {
      show(true)
      return
    }
    let group = observers.get(root)
    if (!group) {
      const callbacks: Observer['callbacks'] = new Map()
      const observer = new IntersectionObserver(
        (entries) => {
          for (const entry of entries) callbacks.get(entry.target)?.(entry.isIntersecting)
        },
        { root, rootMargin: '120px 0px' },
      )
      group = { callbacks, observer }
      observers.set(root, group)
    }
    const { callbacks, observer } = group
    callbacks.set(el, show)
    observer.observe(el)
    return () => {
      observer.unobserve(el)
      callbacks.delete(el)
      if (!callbacks.size) {
        observer.disconnect()
        observers.delete(root)
      }
    }
  }, [])
  return (
    <span
      ref={ref}
      aria-hidden="true"
      className="grid shrink-0 place-items-center"
      style={{ width: size, height: size }}
    >
      {visible && <Icon path={path} size={size} />}
    </span>
  )
}
export function Switch({
  value,
  onChange,
  label,
  disabled = false,
}: {
  value: boolean
  onChange: (v: boolean) => void
  label: string
  disabled?: boolean
}) {
  return (
    <button
      className="switch"
      role="switch"
      aria-checked={value}
      aria-label={label}
      onClick={() => onChange(!value)}
      disabled={disabled}
    >
      <span />
    </button>
  )
}
export function Row({
  label,
  note,
  children,
}: {
  label: string
  note?: ReactNode
  children: ReactNode
}) {
  return (
    <div className="setting-row">
      <div className="grow min-w-0">
        <strong>{label}</strong>
        {note && <div className="note">{note}</div>}
      </div>
      {children}
    </div>
  )
}
export function Key({ value }: { value: string }) {
  return (
    <span className="keyrow">
      {value
        .split('+')
        .filter(Boolean)
        .map((key, i) => (
          <kbd key={i}>{key}</kbd>
        ))}
    </span>
  )
}
export function Close() {
  return (
    <button className="icon-btn close" title="关闭 · Esc" aria-label="关闭" onClick={close}>
      <X size={18} />
    </button>
  )
}
export function Title({ name, sub, children }: { name: string; sub?: string; children?: ReactNode }) {
  return (
    <div className="pageTitle">
      <div>
        <h1>{name}</h1>
        {sub && <p>{sub}</p>}
      </div>
      {children}
    </div>
  )
}
export function Status() {
  const text = useUI((s) => s.message),
    busy = useUI((s) => s.busy)
  if (!text && !busy) return null
  return (
    <div className="toast" role="status">
      {busy ? (
        <LoaderCircle className="animate-spin" size={17} />
      ) : text.startsWith('已') ? (
        <Check size={16} />
      ) : (
        <Info size={16} />
      )}
      {text || '正在核对窗口与布局…'}
      {busy && (
        <button className="textbtn" onClick={() => ctl('cancel-restore')}>
          停止
        </button>
      )}
    </div>
  )
}
export function Confirm({
  title,
  note,
  confirm,
  onYes,
  onNo,
  danger = false,
}: {
  title: string
  note: string
  confirm: string
  onYes: () => void
  onNo: () => void
  danger?: boolean
}) {
  useEffect(() => {
    const cancel = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault()
        e.stopPropagation()
        onNo()
      }
    }
    window.addEventListener('keydown', cancel, true)
    return () => window.removeEventListener('keydown', cancel, true)
  }, [onNo])
  return (
    <div
      className="shade"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onNo()
      }}
    >
      <div className="dialog" role="alertdialog">
        <h2>{title}</h2>
        <p>{note}</p>
        <div className="flex justify-end gap-2">
          <button className="btn" onClick={onNo} autoFocus>
            取消
          </button>
          <button className={danger ? 'btn danger' : 'btn primary'} onClick={onYes}>
            {confirm}
          </button>
        </div>
      </div>
    </div>
  )
}
