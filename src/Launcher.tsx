import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import {
  Search,
  Folder,
  FileText,
  FolderOpen,
  File,
  ListFilter,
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
import { useFileStatus } from './FileSearch'
const item = (a?: Action) => !!a && ['file', 'folder', 'locate'].includes(a.kind)
function shortFolder(path: string) {
  if (path.length <= 32) return path
  const parts = path.split('\\')
  const leaf = parts.pop() || ''
  const parent = parts.pop() || ''
  const tail = (parent.length + leaf.length < 27 && parent ? parent + '\\' : '') + leaf
  return (parts[0] || '') + '\\…\\' + tail
}
function ResultIcon({ action: a, lazy }: { action: Action; lazy: boolean }) {
  const space = useUI((s) => s.data.profile.spaces.find((v) => 'space:' + v.id === a.id))
  if (a.kind === 'app')
    return lazy ? <ListIcon path={a.path} size={27} /> : <Icon path={a.path} size={27} />
  const Symbol =
    a.kind === 'folder'
      ? Folder
      : a.kind === 'file'
        ? FileText
        : a.kind === 'locate'
          ? File
          : a.kind === 'system'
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
  const [fileStatus] = useFileStatus()
  const [filesOnly, filterFiles] = useState(false)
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
  function update(q: string, refresh = false) {
    setQuery(q)
    if (!refresh) {
      select(0)
      pointer.current = false
      list.current?.scrollTo(0, 0)
    }
    const n = ++current.current
    const began = performance.now()
    const task = api<Action[]>('search', { query: q, filesOnly })
    pending.current = task
    void task
      .then((v) => {
        if (n === current.current && state().route.seq === seq && state().route.page === 'launcher') {
          committed.current = n
          if (refresh && selected > 0) {
            const prior = results[selected]
            const pos = v.findIndex((a) => a.id === prior?.id || (item(a) && a.path === prior?.path))
            select(pos < 0 ? 0 : pos)
          }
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
  }, [data.indexed, data.indexing, filesOnly])
  useEffect(() => {
    const q = ref.current?.value
    if (!q || !fileStatus || composing.current) return
    const t = window.setTimeout(() => {
      if (q === ref.current?.value && !executing.current) update(q, true)
    }, 80)
    return () => window.clearTimeout(t)
  }, [fileStatus?.version])
  useEffect(() => {
    if (!pointer.current)
      list.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest' })
  }, [selected, results])
  async function execute(a?: Action, reveal = false) {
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
      if (item(a)) {
        await api('open_item', { id: a.id, reveal })
        return
      }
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
          placeholder={
            filesOnly ? '输入文件名、拼音或 .pdf 等扩展名' : '搜索应用、文件、工作空间，或输入算式'
          }
          autoFocus
          ref={ref}
          autoComplete="off"
          role="combobox"
          aria-autocomplete="list"
          aria-label="搜索应用、文件、工作空间和算式"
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
          maxLength={260}
          value={query}
          onChange={(e) => update(e.target.value)}
          onKeyDown={(e) => {
            if (composing.current || e.nativeEvent.isComposing || e.keyCode === 229) {
              e.stopPropagation()
              return
            }
            if (e.ctrlKey && e.key.toLowerCase() === 'f') {
              e.preventDefault()
              filterFiles(!filesOnly)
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
                  if (n === current.current) return execute(v[selected], e.ctrlKey)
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
        <div className="scope-tabs">
          <button
            aria-pressed={!filesOnly}
            onClick={() => {
              filterFiles(false)
              ref.current?.focus()
            }}
          >
            全部
          </button>
          <button
            aria-pressed={filesOnly}
            aria-label="只看文件"
            title="只看文件与文件夹 · Ctrl + F"
            onClick={() => {
              filterFiles(true)
              ref.current?.focus()
            }}
          >
            <ListFilter size={13} />
            文件
          </button>
        </div>
        <span className="grow">
          {filesOnly
            ? fileStatus?.options.disabled
              ? '文件搜索已关闭'
              : fileStatus?.scanning
                ? (fileStatus.reused ? '核对变更 · ' : '扫描中 · ') +
                  fileStatus.count.toLocaleString() +
                  ' 项'
                : (fileStatus?.count ?? 0).toLocaleString() + ' 项已索引'
            : query
              ? '搜索结果'
              : results.some((a) => a.sub.startsWith('最近'))
                ? '最近与常用'
                : '快捷操作与应用'}
        </span>
        {(data.indexing || fileStatus?.scanning) && <LoaderCircle size={14} className="animate-spin" />}
        <button className="file-settings" onClick={() => go('settings', 'files')}>
          搜索范围
        </button>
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
            data-kind={a.kind}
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
            {item(a) ? (
              <>
                <small className="file-parent truncate" title={a.sub}>
                  <bdi dir="ltr">{shortFolder(a.sub)}</bdi>
                </small>
                <span
                  className="file-reveal"
                  title="在文件夹中显示 · Ctrl + Enter"
                  onClick={(e) => {
                    e.stopPropagation()
                    if (committed.current === current.current) void execute(a, true)
                  }}
                >
                  <FolderOpen size={16} />
                </span>
              </>
            ) : (
              <>
                <small>{a.sub}</small>
                <span className="w-5">{i === selected && <CornerDownLeft size={15} />}</span>
              </>
            )}
          </button>
        ))}
        {ready && !results.length && (
          <div className="empty">
            <Command size={30} />
            <p>
              {!query && filesOnly
                ? '输入文件名开始搜索'
                : fileStatus?.scanning
                  ? '正在索引，请稍候…'
                  : fileStatus?.options.disabled
                    ? '文件搜索已关闭'
                    : '没有匹配项，试试拼音或扩展名'}
            </p>
            <button className="btn small" onClick={() => go('settings', 'files')}>
              设置文件搜索范围
            </button>
          </div>
        )}
      </div>
      <footer>
        <img src="/aether.svg" width={20} alt="" />
        <span className="brand">Aether</span>
        <span className="grow" />
        <ArrowUp />
        <ArrowDown /> 选择 <span className="gapline" />
        <CornerDownLeft />{' '}
        {results[selected]?.kind === 'locate'
          ? '在文件夹中显示'
          : item(results[selected])
            ? '打开'
            : '执行'}{' '}
        {item(results[selected]) && results[selected].kind !== 'locate' && (
          <>
            <span className="gapline" />
            Ctrl + Enter 定位
          </>
        )}
        <span className="gapline" />
        <button onClick={() => go('settings')}>
          设置 <ChevronRight size={13} />
        </button>
      </footer>
    </div>
  )
}
