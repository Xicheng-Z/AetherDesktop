import { useEffect, useRef, useState } from 'react'
import WallTuner from './WallTuner'
import {
  Check,
  ChevronLeft,
  ChevronRight,
  CirclePlay,
  Film,
  FolderOpen,
  Image as Picture,
  ImageOff,
  Images,
  Layers,
  LoaderCircle,
  MonitorPlay,
  Pause,
  Play,
  RefreshCw,
  RotateCcw,
  Search,
  VolumeX,
  Volume2,
  Wallpaper,
  SlidersHorizontal,
  X,
} from 'lucide-react'
import { api, useUI } from './bridge'
import './wall.css'

type WallInfo = {
  kind: 'builtin' | 'image' | 'gif' | 'video' | 'engine'
  name: string
  paused: boolean
  issue: string
  upgrade: boolean
  source: string
}
type WallItem = {
  id: string
  title: string
  kind: string
  source: string
  preview: boolean
  live: boolean
  current: boolean
}
type Playback = { action: 'live'; item: WallItem } | { action: 'resume'; name: string }
const sources = ['全部', '本地壁纸', 'Wallpaper Engine']
const types: Record<string, string> = {
  builtin: '内置背景',
  engine: '引擎实时播放',
  image: '图片',
  gif: 'GIF',
  video: '视频',
  scene: '场景',
  web: '网页',
  other: '其他项目',
}
const pageSize = 18
const direct = (kind: string) => ['image', 'video', 'gif'].includes(kind)
const canPlay = (item: WallItem) => item.live === true && (item.kind === 'scene' || item.kind === 'web')
const typeName = (kind: string) => (Object.hasOwn(types, kind) ? types[kind] : types.other)

function WallCard({
  item,
  disabled,
  selected,
  choose,
}: {
  item: WallItem
  disabled: boolean
  selected: boolean
  choose: (item: WallItem) => void
}) {
  const [broken, failed] = useState(false)
  const [inView, setInView] = useState(false)
  const card = useRef<HTMLButtonElement>(null)
  // Full-resolution GIFs may be their own preview. Keep animation decoders
  // only for nearby cards, even when WebView2 preloads several pages ahead.
  useEffect(() => {
    const target = card.current
    if (!target || !item.preview) return
    const observer = new IntersectionObserver(([entry]) => setInView(entry.isIntersecting), {
      root: target.closest('.wall-results'),
      rootMargin: '32px 0px',
    })
    observer.observe(target)
    return () => observer.disconnect()
  }, [item.preview])
  const previewOnly = !direct(item.kind)
  const allowed = !previewOnly || canPlay(item)
  const title = item.title || '未命名壁纸'
  const action = !allowed ? '仅供浏览' : previewOnly ? '播放原项目' : '应用'
  const Symbol =
    item.kind === 'video' ? Film : item.kind === 'gif' ? Images : previewOnly ? Layers : Picture
  return (
    <button
      ref={card}
      className="wall-card"
      type="button"
      aria-pressed={selected}
      data-kind={item.kind}
      data-source={item.source}
      title={title + ' · ' + item.source + ' · ' + action}
      aria-label={action + ' · ' + title}
      onClick={() => choose(item)}
      disabled={disabled || !allowed}
    >
      <span className="wall-cover">
        {item.preview && inView && !broken ? (
          <img
            src={'http://aether-wall.localhost/thumb/' + encodeURIComponent(item.id)}
            alt=""
            draggable={false}
            loading="lazy"
            decoding="async"
            onError={() => failed(true)}
          />
        ) : broken ? (
          <ImageOff size={26} />
        ) : (
          <Symbol size={29} />
        )}
        {selected && (
          <span className="wall-selected">
            <Check size={14} />
          </span>
        )}
        <span className="wall-kind">
          {item.current ? '当前 · ' : ''}
          {typeName(item.kind)}
        </span>
        {previewOnly && <span className="wall-preview-label">{action}</span>}
        {item.kind === 'video' && <CirclePlay size={21} className="wall-film" />}
      </span>
      <span className="wall-card-name truncate">{title}</span>
      <small className="truncate">{item.source}</small>
    </button>
  )
}

export default function WallPicker({ close }: { close: () => void }) {
  const data = useUI((s) => s.data)
  const settings = data.profile.settings
  const [current, setCurrent] = useState<WallInfo | null>(null)
  const [items, setItems] = useState<WallItem[]>([])
  const [source, setSource] = useState(sources[0])
  const [kind, setKind] = useState('')
  const [query, setQuery] = useState('')
  const [page, setPage] = useState(0)
  const [editing, tune] = useState(false)
  const [loading, setLoading] = useState(true)
  const [busy, setBusy] = useState(false)
  const [actionError, setActionError] = useState('')
  const [libraryError, setLibraryError] = useState('')
  const [message, setMessage] = useState('')
  const [version, setVersion] = useState(0)
  const [selection, setSelection] = useState('')
  const [pending, confirm] = useState<Playback | null>(null)
  const confirmation = useRef<HTMLDivElement>(null)
  const cancelButton = useRef<HTMLButtonElement>(null)
  const priorFocus = useRef<HTMLElement | null>(null)
  const request = useRef(0)
  const applying = useRef(false)
  const offered = useRef(false)
  const panel = useRef<HTMLDivElement>(null)
  const results = useRef<HTMLDivElement>(null)
  const search = useRef<HTMLInputElement>(null)
  const engine = current?.kind === 'engine'
  const animated = current?.kind === 'gif' || current?.kind === 'video' || engine
  const ecoPause = settings.eco && !engine
  const visible =
    settings.stageDesktop && settings.stage && settings.workspace && !data.paused && !data.quiet

  useEffect(() => {
    const previous = document.activeElement
    search.current?.focus()
    return () => {
      if (previous instanceof HTMLElement && previous.isConnected) previous.focus()
    }
  }, [])
  function ask(playback: Playback) {
    if (applying.current || pending) return
    priorFocus.current = document.activeElement instanceof HTMLElement ? document.activeElement : null
    confirm(playback)
  }
  useEffect(() => {
    if (pending) cancelButton.current?.focus()
    else if (priorFocus.current) {
      const previous = priorFocus.current
      priorFocus.current = null
      if (previous.isConnected && !applying.current) previous.focus({ preventScroll: true })
      else search.current?.focus({ preventScroll: true })
    }
  }, [pending])
  useEffect(() => {
    if (editing) return
    const key = (e: KeyboardEvent) => {
      if (e.isComposing) return
      if (e.key === 'Escape') {
        e.stopPropagation()
        e.preventDefault()
        if (pending) confirm(null)
        else if (!applying.current) close()
      } else if (e.key === 'Tab' && panel.current) {
        const scope = confirmation.current ?? panel.current
        const fields = scope.querySelectorAll<HTMLElement>('input:enabled,select:enabled,button:enabled')
        const first = fields[0],
          last = fields[fields.length - 1]
        if (!first) return
        if (
          !scope.contains(document.activeElement) ||
          (e.shiftKey ? document.activeElement === first : document.activeElement === last)
        ) {
          e.preventDefault()
          const next = e.shiftKey ? last : first
          next.focus()
        }
      }
    }
    window.addEventListener('keydown', key, true)
    return () => window.removeEventListener('keydown', key, true)
  }, [close, pending, editing])

  useEffect(() => {
    if (current?.upgrade && current.paused && !offered.current && visible && !current.issue) {
      offered.current = true
      ask({ action: 'resume', name: current.name })
    }
  }, [current, visible])
  async function readInfo() {
    const n = ++request.current
    const info = await api<WallInfo>('wall_info')
    if (n === request.current) setCurrent(info)
  }
  useEffect(() => {
    let cancelled = false
    setLoading(true)
    setLibraryError('')
    void readInfo().catch((error) => {
      if (!cancelled && !applying.current) setActionError(String(error))
    })
    void api<WallItem[]>('wall_library')
      .then((rows) => {
        if (!cancelled) setItems(rows.filter((row) => row.id && row.id !== 'builtin'))
      })
      .catch((error) => {
        if (!cancelled) {
          setItems([])
          setLibraryError(String(error))
        }
      })
      .finally(() => {
        if (!cancelled) setLoading(false)
      })
    return () => {
      cancelled = true
      request.current++
    }
  }, [version])

  // Decoders report errors asynchronously after a selection has been saved.
  // Read a bounded number of times while the picker is open, never on idle.
  useEffect(() => {
    if (!visible || busy || !current || current.kind === 'builtin') return
    const timers = [750, 2600].map((ms) =>
      window.setTimeout(() => {
        if (!applying.current) void readInfo().catch(() => {})
      }, ms),
    )
    return () => timers.forEach((id) => window.clearTimeout(id))
  }, [current?.kind, visible, busy, selection, version])

  async function act(
    operation: 'pick' | 'reset' | 'choose' | 'pause' | 'live' | 'resume',
    item?: WallItem,
  ) {
    if (applying.current) return
    applying.current = true
    setBusy(true)
    setMessage('')
    setActionError('')
    try {
      if (operation === 'pick') {
        if (!(await api<boolean>('wall_pick'))) return
      } else if (operation === 'live') {
        if (
          pending?.action !== 'live' ||
          !item ||
          item !== pending.item ||
          !items.includes(item) ||
          !canPlay(item)
        ) {
          throw new Error('项目列表已变化，请重新选择。')
        }
        await api('wall_live', { id: item.id })
      } else if (operation === 'resume') {
        if (
          pending?.action !== 'resume' ||
          !current?.paused ||
          !engine ||
          current.name !== pending.name
        ) {
          throw new Error('当前背景已变化，请重新选择。')
        }
        await api('wall_pause', { paused: false })
      } else if (operation === 'pause') {
        if (!current || !animated || ecoPause || (engine && current.paused)) return
        await api('wall_pause', { paused: !current.paused })
      } else if (operation === 'reset') {
        await api('wall_choose', { id: 'builtin' })
      } else {
        if (!item || !items.includes(item) || !direct(item.kind)) return
        await api('wall_choose', { id: item.id })
      }
      if (operation !== 'pause' && operation !== 'resume') setSelection(item?.id || '')
      await readInfo()
      if (operation === 'live' || operation === 'resume') setMessage('已提交引擎播放请求')
      else if (operation === 'pause') setMessage(current?.paused ? '已恢复播放' : '已暂停播放')
      else if (operation === 'reset') setMessage('已恢复默认背景')
      else setMessage(visible ? '已更换背景' : '背景已保存')
    } catch (error) {
      setActionError(String(error))
      await readInfo().catch(() => {})
    } finally {
      applying.current = false
      setBusy(false)
    }
  }
  const q = query.trim().toLocaleLowerCase()
  const matches = items.filter(
    (item) =>
      (source === sources[0] || item.source === source) &&
      (!kind ||
        (kind === 'preview' && !direct(item.kind)) ||
        (kind === 'engine' && canPlay(item)) ||
        kind === item.kind) &&
      (!q || item.title.toLocaleLowerCase().includes(q)),
  )
  const upstream = items.filter((i) => i.current && canPlay(i))
  const pages = Math.max(1, Math.ceil(matches.length / pageSize))
  const index = Math.min(page, pages - 1)
  const cards = matches.slice(index * pageSize, (index + 1) * pageSize)
  const error = actionError || current?.issue || ''
  const path = data.dir.replace(/[\\/]+$/, '') + '\\Wallpapers'
  useEffect(() => {
    results.current?.scrollTo(0, 0)
  }, [source, kind, query, index, version])
  if (editing) return <WallTuner back={() => tune(false)} />
  return (
    <div
      className="shade wall-shade"
      onMouseDown={(e) => {
        if (e.target !== e.currentTarget || applying.current) return
        if (pending) confirm(null)
        else close()
      }}
    >
      <div
        role="alertdialog"
        aria-modal="true"
        aria-label="更换背景"
        ref={panel}
        className="wall-picker"
        inert={!!pending}
      >
        <div className="wall-top">
          <Wallpaper className="accent" size={20} />
          <h2 className="grow">更换背景</h2>
          {upstream.length === 1 && (
            <button
              className="btn small wall-follow"
              type="button"
              title={upstream[0].title + ' · 使用该项目和已保存的参数'}
              disabled={busy}
              onClick={() => ask({ action: 'live', item: upstream[0] })}
            >
              <MonitorPlay size={15} />
              使用 Wallpaper 当前壁纸
            </button>
          )}
          <button
            type="button"
            className="btn primary"
            disabled={busy}
            onClick={() => act('pick')}
            title="PNG、JPG、JPEG、BMP、WebP、GIF、MP4、M4V、WebM、MOV。视频播放取决于系统解码支持。"
          >
            <FolderOpen size={15} />
            选择文件
          </button>
          <button
            type="button"
            className="icon-btn"
            aria-label="关闭背景选择"
            title="关闭 · Esc"
            disabled={busy}
            onClick={close}
          >
            <X size={18} />
          </button>
        </div>
        <div className="wall-current" aria-live="polite">
          <div className={'wall-symbol ' + (current?.kind === 'builtin' ? 'builtin' : '')}>
            {engine ? (
              <MonitorPlay size={21} />
            ) : current?.kind === 'video' ? (
              <Film size={21} />
            ) : (
              <Images size={21} />
            )}
          </div>
          <div className="wall-identity grow">
            <small>
              当前背景{current && ' · ' + typeName(current.kind)}
              {current?.source && current.kind !== 'builtin' && ' · ' + current.source}
              {animated && (ecoPause ? ' · 节能模式已暂停播放' : current?.paused && ' · 已暂停')}
            </small>
            <strong className="truncate" title={current?.name}>
              {current ? current.name || 'Aether 默认背景' : error ? '暂时无法读取' : '正在读取…'}
            </strong>
          </div>
          {engine && (
            <button
              type="button"
              className="btn small"
              aria-label="壁纸参数"
              disabled={busy}
              onClick={() => tune(true)}
            >
              <SlidersHorizontal size={14} />
              壁纸参数
            </button>
          )}
          {animated && (
            <button
              className="btn small"
              type="button"
              disabled={busy || ecoPause}
              title={ecoPause ? '关闭节能模式后可控制播放' : undefined}
              onClick={() => {
                if (engine && current?.paused) ask({ action: 'resume', name: current.name })
                else void act('pause')
              }}
            >
              {current?.paused ? <Play size={14} /> : <Pause size={14} />}
              {current?.upgrade ? '播放原项目' : current?.paused ? '恢复播放' : '暂停播放'}
            </button>
          )}
          <button
            type="button"
            className="btn small"
            disabled={busy || (current?.kind === 'builtin' && !error)}
            onClick={() => act('reset')}
          >
            <RotateCcw size={14} />
            恢复默认
          </button>
        </div>
        {engine && (
          <p className="wall-engine-note">
            {current?.upgrade
              ? '已识别旧版低清预览，请点击「播放原项目」切换。'
              : '按屏幕分辨率渲染。暂停时显示内置背景，恢复时会重新加载项目。'}
          </p>
        )}
        {(error || !visible || message || busy) && (
          <div className={'wall-notice ' + (error ? 'problem' : '')} role="status">
            {busy
              ? '正在处理…'
              : error
                ? error
                : !visible
                  ? '当前未显示独立桌面。所选背景将在下次显示时生效。'
                  : message}
          </div>
        )}
        <div className="wall-toolbar">
          <div className="wall-sources" role="group" aria-label="壁纸来源">
            {sources.map((label, i) => (
              <button
                type="button"
                key={label}
                aria-label={label}
                title={i === 1 ? path : undefined}
                aria-pressed={source === label}
                onClick={() => {
                  setSource(label)
                  setPage(0)
                }}
              >
                {label}
                <small>{i === 0 ? items.length : items.filter((w) => w.source === label).length}</small>
              </button>
            ))}
          </div>
          <label className="wall-search">
            <Search size={15} />
            <input
              ref={search}
              type="text"
              maxLength={120}
              autoComplete="off"
              aria-label="搜索壁纸"
              placeholder="搜索壁纸"
              value={query}
              onChange={(e) => {
                setQuery(e.target.value)
                setPage(0)
              }}
            />
          </label>
          <select
            aria-label="壁纸类型"
            value={kind}
            onChange={(e) => {
              setKind(e.target.value)
              setPage(0)
            }}
          >
            <option value="">全部类型</option>
            <option value="image">图片</option>
            <option value="gif">GIF</option>
            <option value="video">视频</option>
            <option value="engine">引擎播放</option>
            <option value="preview">项目预览</option>
          </select>
          <button
            type="button"
            title="刷新壁纸库"
            aria-label="刷新壁纸库"
            className="icon-btn"
            disabled={loading || busy}
            onClick={() => {
              setVersion((v) => v + 1)
              setActionError('')
              setMessage('')
              setPage(0)
            }}
          >
            <RefreshCw size={15} className={loading ? 'animate-spin' : ''} />
          </button>
        </div>
        <div className="wall-results" ref={results} aria-label="壁纸库" aria-busy={loading}>
          {loading ? (
            <div className="wall-empty">
              <LoaderCircle className="animate-spin" size={25} />
              正在读取本地壁纸…
            </div>
          ) : libraryError ? (
            <div className="wall-empty">
              <ImageOff size={28} />
              <strong>无法读取壁纸库</strong>
              <span>{libraryError}</span>
            </div>
          ) : cards.length ? (
            <div className="wall-grid">
              {cards.map((item) => (
                <div key={version + '-' + item.id} className="wall-tile">
                  <WallCard
                    item={item}
                    disabled={busy}
                    selected={!engine && item.id === selection && !current?.issue}
                    choose={(selected) =>
                      canPlay(selected)
                        ? ask({ action: 'live', item: selected })
                        : void act('choose', selected)
                    }
                  />
                  {canPlay(item) && (
                    <button
                      type="button"
                      className="wall-engine-play"
                      aria-label={'引擎播放 · ' + (item.title || '未命名壁纸')}
                      aria-pressed={engine && item.id === selection && !current?.issue}
                      disabled={busy}
                      onClick={() => ask({ action: 'live', item })}
                    >
                      <MonitorPlay size={15} />
                      引擎播放
                    </button>
                  )}
                </div>
              ))}
            </div>
          ) : (
            <div className="wall-empty">
              <Images size={30} />
              <strong>
                {query || kind
                  ? '未找到匹配的背景'
                  : source === sources[2]
                    ? '未找到本地 Wallpaper Engine 项目'
                    : '暂无本地壁纸'}
              </strong>
              {query || kind ? (
                <button
                  className="textbtn"
                  type="button"
                  onClick={() => {
                    setQuery('')
                    setKind('')
                    setPage(0)
                  }}
                >
                  清除筛选
                </button>
              ) : source === sources[2] ? (
                <span>请先在 Wallpaper Engine 下载项目，再刷新壁纸库。</span>
              ) : (
                <span>
                  将图片、GIF 或视频放入以下目录后刷新，也可直接选择文件。<code>{path}</code>
                </span>
              )}
            </div>
          )}
        </div>
        <div className="wall-bottom">
          <div className="grow">
            <span className="wall-stats">{matches.length} 项</span>
            {pages > 1 && (
              <span className="wall-pages">
                <button
                  type="button"
                  className="icon-btn"
                  aria-label="上一页"
                  disabled={index === 0}
                  onClick={() => setPage(index - 1)}
                >
                  <ChevronLeft size={15} />
                </button>
                {index + 1} / {pages}
                <button
                  type="button"
                  className="icon-btn"
                  aria-label="下一页"
                  disabled={index === pages - 1}
                  onClick={() => setPage(index + 1)}
                >
                  <ChevronRight size={15} />
                </button>
              </span>
            )}
          </div>
          <span>
            {engine ? (
              <>
                <Volume2 size={14} />
                引擎项目可能有声音
              </>
            ) : (
              <>
                <VolumeX size={14} /> 本地 GIF 与视频无声循环
              </>
            )}
          </span>
        </div>
        <p className="wall-footnote">
          缩略图仅供浏览。点击场景或网页将使用 Wallpaper Engine 播放原项目，请仅播放可信项目。
        </p>
      </div>
      {pending && (
        <div
          className="shade wall-engine-shade"
          onMouseDown={(e) => {
            if (e.target === e.currentTarget) confirm(null)
          }}
        >
          <div
            ref={confirmation}
            className="dialog wall-engine-confirm"
            role="alertdialog"
            aria-modal="true"
            aria-labelledby="wall-confirm-title"
            aria-describedby="wall-confirm-info"
          >
            <h2 id="wall-confirm-title">
              <MonitorPlay size={20} className="accent" />
              {pending.action === 'resume' && current?.upgrade
                ? '切换到原始壁纸？'
                : pending.action === 'resume'
                  ? '重新加载引擎项目？'
                  : '使用 Wallpaper Engine 播放？'}
            </h2>
            <strong className="wall-project" dir="auto">
              {pending.action === 'resume' ? pending.name : pending.item.title || '未命名壁纸'}
            </strong>
            <div id="wall-confirm-info">
              <p>
                {pending.action === 'resume' &&
                  current?.upgrade &&
                  '旧版选中的是低清预览图，已找到对应的原始项目。'}
                {pending.action === 'live' &&
                  pending.item.current &&
                  '已匹配 Wallpaper 当前壁纸，播放时自动读取已保存的参数。'}
                请先运行 Wallpaper Engine。Aether 会按屏幕分辨率独立渲染，不切换 Windows
                壁纸，不转发鼠标操作。引擎未运行时保留原选择。
              </p>
              <p className="wall-engine-warning">
                项目可能播放声音，网页还会运行项目脚本。请仅播放可信项目。
              </p>
            </div>
            <div className="wall-confirm-actions">
              <button ref={cancelButton} type="button" className="btn" onClick={() => confirm(null)}>
                取消
              </button>
              <button
                type="button"
                aria-label="开始播放"
                className="btn primary"
                disabled={busy}
                onClick={() => {
                  if (applying.current) return
                  confirm(null)
                  if (pending.action === 'live') void act('live', pending.item)
                  else void act('resume')
                }}
              >
                <Play size={14} />
                开始播放
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  )
}
