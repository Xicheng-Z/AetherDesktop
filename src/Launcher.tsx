import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import {
  Search,
  CornerDownLeft,
  Calculator,
  Layers3,
  Settings2,
  ArrowUp,
  ArrowDown,
  Command,
  ChevronRight,
  X,
  Monitor,
  LoaderCircle,
} from 'lucide-react'
import { api, state, begin, close, go, toast, useUI, type Action } from './bridge'
import { Icon, Key, Glyph, ListIcon } from './common'
function ResultIcon({ action: a, lazy }: { action: Action; lazy: boolean }) {
  const space = useUI((s) => s.data.profile.spaces.find((v) => 'space:' + v.id === a.id))
  if (a.kind === 'app')
    return lazy ? <ListIcon path={a.path} size={27} /> : <Icon path={a.path} size={27} />
  const Symbol =
    a.kind === 'system'
      ? Monitor
      : a.kind === 'calc'
        ? Calculator
        : a.id === 'panel:spaces'
          ? Layers3
          : Settings2
  return (
    <span className="cmd-icon" style={{ color: space?.color }}>
      {space ? <Glyph name={space.icon} /> : <Symbol size={18} />}
    </span>
  )
}
export function Launcher() {
  const [query, setQuery] = useState(''),
    [selected, select] = useState(0)
  const [results, show] = useState<Action[]>([])
  const [ready, setReady] = useState(false)
  const data = useUI((s) => s.data)
  const ref = useRef<HTMLInputElement>(null)
  const pending = useRef<Promise<Action[]>>(Promise.resolve([]))
  const current = useRef(0)
  const list = useRef<HTMLDivElement>(null)
  const pointer = useRef(false)
  const committed = useRef(0)
  const executing = useRef(false)
  const composing = useRef(false)
  const seq = useUI((s) => s.route.seq)
  function update(q: string) {
    setQuery(q)
    select(0)
    pointer.current = false
    list.current?.scrollTo(0, 0)
    const n = ++current.current
    const began = performance.now()
    const task = api<Action[]>('search', { query: q })
    pending.current = task
    void task
      .then((v) => {
        if (n === current.current && state().route.seq === seq && state().route.page === 'launcher') {
          committed.current = n
          show(v)
          setReady(true)
          if (data.diagnostics && q) {
            const elapsed = performance.now() - began
            requestAnimationFrame(() =>
              requestAnimationFrame(() => {
                void api('timings', { key: 'search_raf_ms', samples: [performance.now() - began] })
                void api('timings', { key: 'search_ipc_ms', samples: [elapsed] })
              }),
            )
          }
        }
      })
      .catch((e) => {
        if (n === current.current) {
          show([])
          toast(e)
        }
      })
  }
  useLayoutEffect(() => {
    update(ref.current?.value || '')
  }, [data.indexed, data.indexing])
  useEffect(() => {
    if (!pointer.current)
      list.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest' })
  }, [selected, results])
  async function execute(a?: Action) {
    if (
      !a ||
      composing.current ||
      executing.current ||
      state().route.seq !== seq ||
      state().route.page !== 'launcher' ||
      state().busy
    )
      return
    executing.current = true
    try {
      if (a.kind === 'space') {
        await begin(a.id.slice(6))
        return
      }
      if (a.kind === 'calc') {
        await navigator.clipboard.writeText(a.label)
        await close()
        return
      }
      await api('execute', { id: a.id })
    } catch (e) {
      toast(e)
    } finally {
      executing.current = false
    }
  }
  return (
    <div className="command">
      <div className="query">
        <Search size={23} className="muted" />
        <input
          id="search"
          placeholder="搜索应用、工作空间，或输入算式"
          autoFocus
          ref={ref}
          autoComplete="off"
          role="combobox"
          aria-autocomplete="list"
          aria-label="搜索应用、工作空间和算式"
          aria-expanded={results.length > 0}
          aria-controls="results"
          aria-activedescendant={results[selected] ? 'action-' + selected : undefined}
          onCompositionStart={() => {
            composing.current = true
          }}
          onCompositionEnd={() => {
            composing.current = false
          }}
          spellCheck={false}
          maxLength={128}
          value={query}
          onChange={(e) => update(e.target.value)}
          onKeyDown={(e) => {
            if (composing.current || e.nativeEvent.isComposing || e.keyCode === 229) {
              e.stopPropagation()
              return
            }
            if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
              e.preventDefault()
              pointer.current = false
              if (results.length)
                select((i) => (i + (e.key === 'ArrowDown' ? 1 : -1) + results.length) % results.length)
            }
            if (e.key === 'Enter') {
              e.preventDefault()
              if (e.repeat) return
              const n = current.current
              void pending.current
                .then((v) => {
                  if (n === current.current) return execute(v[selected])
                })
                .catch(() => {})
            }
            if (e.key === 'Escape') {
              e.preventDefault()
              void close()
            }
          }}
        />
        {query ? (
          <button
            title="清空"
            className="icon-btn"
            onClick={() => {
              update('')
              ref.current?.focus()
            }}
          >
            <X size={17} />
          </button>
        ) : (
          <Key value="Esc" />
        )}
      </div>
      <div className="sectionLabel flex items-center justify-between">
        <span>
          {query
            ? '搜索结果'
            : results.some((a) => a.sub.startsWith('最近'))
              ? '最近与常用'
              : '快捷操作与应用'}
        </span>
        {data.indexing && <LoaderCircle size={14} className="animate-spin" />}
      </div>
      <div
        id="results"
        ref={list}
        className="results"
        role="listbox"
        onMouseDown={(e) => e.preventDefault()}
      >
        {results.map((a, i) => (
          <button
            role="option"
            id={'action-' + i}
            title={a.path || undefined}
            aria-selected={selected === i}
            key={a.id}
            className="result"
            onMouseMove={() => {
              pointer.current = true
              select(i)
            }}
            onClick={() => {
              if (committed.current === current.current) void execute(a)
            }}
          >
            <span className="w-8 flex justify-center">
              <ResultIcon action={a} lazy={i >= 8} />
            </span>
            <span className="grow text-left truncate">{a.label}</span>
            <small>{a.sub}</small>
            <span className="w-5">{i === selected && <CornerDownLeft size={15} />}</span>
          </button>
        ))}
        {ready && !results.length && (
          <div className="empty">
            <Command size={30} />
            <p>没有匹配项，试试拼音或应用名称</p>
          </div>
        )}
      </div>
      <footer>
        <img src="/aether.svg" width={20} alt="" />
        <span className="brand">Aether</span>
        <span className="grow" />
        <ArrowUp />
        <ArrowDown /> 选择 <span className="gapline" />
        <CornerDownLeft /> 执行 <span className="gapline" />
        <button onClick={() => go('settings')}>
          设置 <ChevronRight size={13} />
        </button>
      </footer>
    </div>
  )
}
