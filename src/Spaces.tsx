import { ProgramPicker } from './ProgramPicker'
import { Studio, Shortcut } from './Studio'
import { useEffect, useState, useRef, type CSSProperties } from 'react'

import {
  Plus,
  Undo2,
  RefreshCw,
  ArrowLeft,
  ArrowRight,
  Check,
  ChevronRight,
  Trash2,
  Pencil,
  Focus,
  LayoutPanelLeft,
  Monitor,
  AlertCircle,
  CheckCircle2,
  Save,
  Clock3,
} from 'lucide-react'
import {
  useUI,
  binding,
  windows,
  api,
  toast,
  go,
  begin,
  commit,
  close,
  type Space,
  type Win,
  type Monitor as Screen,
} from './bridge'
import { Title, Glyph, Icon, Switch, Confirm, colors, symbols } from './common'
const blank = (): Space => ({
  id: '',
  name: '',
  icon: 'layers',
  color: colors[0],
  quiet: false,
  shortcut: 0,
  windows: [],
})
function shown(w: Win) {
  return w.maximized ? w.screen.work : w.rect
}
function Preview({ items, color, large = false }: { items: Win[]; color: string; large?: boolean }) {
  const screens = Array.from(new Map(items.map((v) => [v.screen.id, v.screen])).values())
  const active = useUI((s) => s.data.screens)
  if (!screens.length && active.length) screens.push(active[0])
  const minX = Math.min(...screens.map((m) => m.bounds.x)),
    minY = Math.min(...screens.map((m) => m.bounds.y))
  const width = Math.max(...screens.map((m) => m.bounds.x + m.bounds.w)) - minX
  const height = Math.max(...screens.map((m) => m.bounds.y + m.bounds.h)) - minY
  return (
    <div className={'preview ' + (large ? 'big' : '')} style={{ '--space': color } as CSSProperties}>
      {width > 0 && height > 0 && (
        <div
          className="canvas"
          style={{
            aspectRatio: width + '/' + height,
            maxWidth: '100%',
            maxHeight: '100%',
            width: 'min(100%, ' + (width / height) * 100 + 'cqh)',
          }}
        >
          {screens.map((m) => (
            <ScreenPreview
              key={m.id}
              monitor={m}
              items={items.filter((w) => w.screen.id === m.id)}
              style={{
                left: ((m.bounds.x - minX) / width) * 100 + '%',
                top: ((m.bounds.y - minY) / height) * 100 + '%',
                width: (m.bounds.w / width) * 100 + '%',
                height: (m.bounds.h / height) * 100 + '%',
              }}
            />
          ))}
        </div>
      )}
      {!items.length && <LayoutPanelLeft size={32} className="muted absolute" />}
    </div>
  )
}
function ScreenPreview({
  monitor,
  items,
  style,
}: {
  monitor: Screen
  items: Win[]
  style: CSSProperties
}) {
  const m = monitor.work
  return (
    <div className="monitor" style={style}>
      {[...items].reverse().map((w, i) => {
        const r = shown(w)
        return (
          <div
            key={i}
            title={w.title}
            className={'mini-win ' + (w.minimized ? 'mini-min' : '')}
            style={{
              left: ((r.x - m.x) / m.w) * 100 + '%',
              top: ((r.y - m.y) / m.h) * 100 + '%',
              width: (r.w / m.w) * 100 + '%',
              height: (r.h / m.h) * 100 + '%',
            }}
          >
            <div className="mini-bar">
              <i />
              <i />
              <i />
            </div>
            <Icon path={w.app.path} size={26} />
          </div>
        )
      })}
    </div>
  )
}
function Stack({ items }: { items: Win[] }) {
  return (
    <div className="stack">
      {items.slice(0, 4).map((w, i) => (
        <span key={i} title={w.title}>
          <Icon path={w.app.path} size={20} />
        </span>
      ))}
      {items.length > 4 && <small>+{items.length - 4}</small>}
    </div>
  )
}
export function Spaces() {
  const data = useUI((s) => s.data),
    busy = useUI((s) => s.busy)
  const [program, showProgram] = useState(false)
  const [session, setSession] = useState<{ base: Space | null; draft: Space } | null>(null)
  const [edit, setEdit] = useState<Space | null>(null),
    [remove, ask] = useState<Space | null>(null)
  const { spaces, settings } = data.profile
  const [live, load] = useState<Win[]>([])
  const [index, focus] = useState(0)
  const selected = Math.min(index, spaces.length - 1)
  const manualStage = !!data.stage?.active && !settings.stageAuto
  const enabled = settings.workspace && !data.paused && !manualStage
  const autoStage = enabled && settings.stage && settings.stageAuto && !data.quiet
  function refresh() {
    void windows().then(load).catch(toast)
  }
  useEffect(() => {
    if (!edit && enabled) refresh()
    if (!enabled) load([])
  }, [edit, enabled])
  useEffect(() => {
    function key(e: KeyboardEvent) {
      if (e.isComposing || session || program) return
      if (e.key === 'Escape' && (remove || edit)) {
        e.preventDefault()
        if (remove) ask(null)
        else setEdit(null)
        return
      }
      if (remove || edit || !spaces.length || !enabled || busy) return
      if (
        e.target instanceof HTMLInputElement ||
        e.target instanceof HTMLButtonElement ||
        e.target instanceof HTMLSelectElement
      )
        return
      const delta = ['ArrowRight', 'ArrowDown'].includes(e.key)
        ? 1
        : ['ArrowLeft', 'ArrowUp'].includes(e.key)
          ? -1
          : 0
      if (delta) {
        e.preventDefault()
        focus((selected + delta + spaces.length) % spaces.length)
      }
      if (e.key === 'Enter') {
        e.preventDefault()
        void begin(spaces[selected].id)
      }
    }
    document.addEventListener('keydown', key)
    return () => document.removeEventListener('keydown', key)
  }, [spaces, selected, enabled, busy, edit, remove, session, program])
  useEffect(() => {
    document.querySelector('.space-tile.selected')?.scrollIntoView({ block: 'nearest' })
  }, [selected])
  if (session) return <Studio session={session} back={() => setSession(null)} />
  if (edit) return <Editor value={edit} finish={() => setEdit(null)} />
  return (
    <>
      <Title
        name="工作空间"
        sub={
          autoStage && (spaces.length > 0 || data.undo)
            ? '恢复或撤销布局时会停止自动调度。'
            : '选取窗口，保存此刻的桌面布局。'
        }
      >
        <div className="flex gap-2">
          <button
            className="btn"
            disabled={!enabled || !data.undo || busy}
            title="恢复上一次切换前的窗口布局"
            onClick={() => begin('undo')}
          >
            <Undo2 size={16} />
            上一次布局
          </button>
          <button className="btn" disabled={!enabled || busy} onClick={() => showProgram(true)}>
            从程序创建
          </button>
          <button className="btn primary" disabled={!enabled || busy} onClick={() => setEdit(blank())}>
            <Plus size={17} />
            新建
          </button>
        </div>
      </Title>
      {manualStage ? (
        <button className="notice" onClick={() => go('settings', 'stage')}>
          请先结束手动分组并还原窗口，点此前往台前调度 <ChevronRight size={15} />
        </button>
      ) : null}
      {!settings.workspace && (
        <button className="notice" onClick={() => go('settings', 'performance')}>
          此模块已关闭，前往性能与模块开启 <ChevronRight size={15} />
        </button>
      )}
      {spaces.length === 0 ? (
        <div className="live-layout">
          <div className="flex items-center justify-between">
            <div className="flex items-center gap-2">
              <Monitor size={17} />
              <b>当前桌面</b>
            </div>
            <button className="icon-btn" title="刷新窗口" disabled={!enabled} onClick={refresh}>
              <RefreshCw size={15} />
            </button>
          </div>
          <Preview large items={live} color={colors[0]} />
          <div className="flex items-center justify-between gap-3">
            <Stack items={live} />
            <span className="muted text-xs">{live.length} 个可管理窗口</span>
            <span className="grow" />
            <button className="btn" disabled={!enabled || !live.length} onClick={() => setEdit(blank())}>
              选择窗口并保存
              <ArrowRight size={15} />
            </button>
          </div>
        </div>
      ) : (
        <div className="space-grid">
          {spaces.map((sp, i) => (
            <article
              className={'space-tile ' + (selected === i ? 'selected' : '')}
              key={sp.id}
              style={{ '--space': sp.color } as CSSProperties}
              onPointerDown={() => focus(i)}
            >
              <div className="space-heading">
                <span style={{ color: sp.color }}>
                  <Glyph name={sp.icon} size={19} />
                </span>
                <b className="truncate grow">{sp.name}</b>
                {sp.quiet && <Focus size={16} />}
                <button
                  title="编辑布局"
                  aria-label="编辑布局"
                  disabled={busy || !enabled}
                  className="icon-btn"
                  onClick={() => setSession({ base: sp, draft: sp })}
                >
                  <LayoutPanelLeft size={15} />
                </button>
                <button title="编辑" aria-label="编辑" className="icon-btn" onClick={() => setEdit(sp)}>
                  <Pencil size={14} />
                </button>
                <button className="icon-btn" title="删除" aria-label="删除" onClick={() => ask(sp)}>
                  <Trash2 size={14} />
                </button>
              </div>
              <button
                className="block w-full"
                disabled={!enabled || busy}
                title={'恢复 ' + sp.name}
                onClick={() => begin(sp.id)}
              >
                <Preview items={sp.windows} color={sp.color} />
              </button>
              <div className="flex items-center gap-2">
                {binding(sp) ? (
                  <span
                    className="text-xs"
                    style={{
                      color: data.keys.direct.includes(sp.id) ? 'var(--muted)' : 'var(--danger)',
                    }}
                  >
                    {data.keys.direct.includes(sp.id)
                      ? binding(sp).replaceAll('+', ' + ')
                      : '快捷键未生效'}
                  </span>
                ) : (
                  <Stack items={sp.windows} />
                )}
                <span className="grow" />
                <button className="btn small" disabled={!enabled || busy} onClick={() => begin(sp.id)}>
                  恢复 <ArrowRight size={14} />
                </button>
              </div>
            </article>
          ))}
        </div>
      )}
      <div className="detail-line">
        <Clock3 size={15} />
        {spaces.length
          ? '方向键选择，Enter 恢复。缺失应用会先征求你的同意。'
          : '仅保存窗口布局，不保存应用内的文档、标签页或未保存内容。'}
      </div>
      {program && (
        <ProgramPicker
          close={() => showProgram(false)}
          done={(win) =>
            setSession({
              base: null,
              draft: { ...blank(), name: win.app.name.slice(0, 36), windows: [win] },
            })
          }
        />
      )}
      {remove && (
        <Confirm
          title={'删除「' + remove.name + '」？'}
          note="只删除布局快照，当前窗口会原样保留。"
          danger
          confirm="删除"
          onNo={() => ask(null)}
          onYes={async () => {
            try {
              await api('space_delete', { id: remove.id })
              ask(null)
            } catch (e) {
              toast(e)
            }
          }}
        />
      )}
    </>
  )
}
function Editor({ value, finish }: { value: Space; finish: () => void }) {
  const [sp, edit] = useState(value),
    [live, setLive] = useState<Win[]>([]),
    [recapture, setNew] = useState(!value.id)
  const [saving, save] = useState(false)
  const init = useRef(false)
  function refresh() {
    void windows()
      .then((v) => {
        setLive(v)
        edit((old) => ({
          ...old,
          windows: v.filter((w) =>
            old.windows.some((sel) => w.hwnd === sel.hwnd && sel.born === w.born),
          ),
        }))
      })
      .catch(toast)
  }
  useEffect(() => {
    if (!init.current && !value.id) refresh()
    init.current = true
  }, [])
  async function submit() {
    if (saving || !sp.name.trim() || !sp.windows.length) return
    save(true)
    try {
      await api('space_save', { space: { ...sp, name: sp.name.trim() }, resnapshot: recapture })
      finish()
      toast('已保存「' + sp.name.trim() + '」')
    } catch (e) {
      toast(e)
    } finally {
      save(false)
    }
  }
  const options = recapture ? live : value.windows
  return (
    <>
      <div className="editor-heading">
        <button className="icon-btn" title="返回" onClick={finish}>
          <ArrowLeft size={19} />
        </button>
        <h1>{value.id ? '编辑工作空间' : '新建工作空间'}</h1>
        <span className="grow" />
        <button
          className="btn primary"
          disabled={saving || !sp.name.trim() || !sp.windows.length}
          onClick={submit}
        >
          <Save size={15} />
          保存布局
        </button>
      </div>
      <div className="editor">
        <section>
          <label className="caption">名称</label>
          <input
            className="field"
            placeholder="为工作空间命名"
            value={sp.name}
            autoFocus
            maxLength={36}
            onChange={(e) => edit({ ...sp, name: e.target.value })}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && !e.nativeEvent.isComposing) void submit()
            }}
          />
          <div className="choices">
            {Object.keys(symbols)
              .slice(0, 8)
              .map((k) => (
                <button
                  key={k}
                  aria-label={k}
                  className="icon-btn"
                  aria-pressed={sp.icon === k}
                  onClick={() => edit({ ...sp, icon: k })}
                >
                  <Glyph name={k} size={17} />
                </button>
              ))}
          </div>
          <div className="palette">
            {colors.map((c) => (
              <button
                style={{ background: c }}
                key={c}
                aria-label={c}
                onClick={() => edit({ ...sp, color: c })}
              >
                {sp.color === c && <Check size={14} />}
              </button>
            ))}
          </div>
          <Preview items={sp.windows} color={sp.color} />
          <div className="flex items-center gap-2 mt-4">
            <Focus size={16} />
            <b className="grow">专注模式</b>
            <Switch value={sp.quiet} label="专注模式" onChange={(quiet) => edit({ ...sp, quiet })} />
          </div>
          <p className="note">恢复后隐藏 Dock 并减少后台工作。</p>
          <div className="mt-4 flex gap-2 items-center justify-between">
            <b>直接切换</b>
            <Shortcut value={sp} onChange={(key) => edit({ ...sp, ...key })} />
          </div>
        </section>
        <section className="window-picker">
          <div className="flex items-center gap-2">
            <b className="grow">
              {recapture ? '选择窗口' : '已保存窗口'} · {sp.windows.length}
            </b>
            {recapture ? (
              <>
                <button
                  className="textbtn"
                  onClick={() => edit({ ...sp, windows: sp.windows.length === live.length ? [] : live })}
                >
                  {sp.windows.length === live.length ? '清空' : '全选'}
                </button>
                <button title="刷新" className="icon-btn" onClick={() => refresh()}>
                  <RefreshCw size={14} />
                </button>
              </>
            ) : (
              <button
                className="textbtn"
                onClick={() => {
                  setNew(true)
                  refresh()
                }}
              >
                重新采集
              </button>
            )}
          </div>
          <div className="win-scroll">
            {options.map((w, i) => {
              const selected = sp.windows.some(
                (v) => v === w || (w.hwnd && v.hwnd === w.hwnd && v.born === w.born),
              )
              return (
                <button
                  key={i}
                  title={w.title + '\n' + w.app.path}
                  aria-pressed={!!selected}
                  className="window-item"
                  disabled={!recapture}
                  onClick={() =>
                    edit({
                      ...sp,
                      windows: selected
                        ? sp.windows.filter((v) => v.hwnd !== w.hwnd)
                        : live.filter(
                            (v) => sp.windows.some((t) => t.hwnd === v.hwnd) || v.hwnd === w.hwnd,
                          ),
                    })
                  }
                >
                  <Icon path={w.app.path} size={29} />
                  <div className="grow min-w-0">
                    <div className="truncate">{w.title}</div>
                    <p className="truncate">
                      {w.app.name} ·{' '}
                      {w.minimized ? '最小化' : w.maximized ? '最大化' : w.rect.w + ' × ' + w.rect.h}
                    </p>
                  </div>
                  {recapture && <span className="check">{selected && <Check size={12} />}</span>}
                </button>
              )
            })}
            {!options.length && <div className="empty">未发现可管理窗口</div>}
          </div>
          <div className="note">
            {recapture ? '按下保存时采集所选窗口的最新布局。' : '更改名称、标记和专注选项会保留原快照。'}
          </div>
        </section>
      </div>
    </>
  )
}
export function Resolve({ back }: { back: () => void }) {
  const plan = useUI((s) => s.plan),
    report = useUI((s) => s.report),
    busy = useUI((s) => s.busy)
  const [targets, choose] = useState(() => plan?.slots.map((v) => String(v.selected ?? 'skip')) ?? [])
  if (!plan)
    return (
      <button className="btn" onClick={back}>
        返回工作空间
      </button>
    )
  const selected = targets.filter((v) => v !== 'skip' && v !== 'launch')
  const duplicate = new Set(selected).size !== selected.length
  const launches = targets.flatMap((v, i) =>
    v === 'launch' ? [plan.slots[i].target.app.path.toLowerCase()] : [],
  )
  const repeatedLaunch = launches.length !== new Set(launches).size
  if (report)
    return (
      <>
        <Title name={report.cancelled ? '已停止恢复' : '布局恢复结果'} sub={plan.space.name} />
        <div className="notice">
          <CheckCircle2 size={18} />
          已验证 {report.applied} 个窗口，跳过或未确认 {report.skipped} 个
        </div>
        {report.launched > 0 && (
          <p className="note">已发出 {report.launched} 次启动请求。撤销布局会保留打开的应用。</p>
        )}
        {report.notes.map((n, i) => (
          <div className="report-note" key={i}>
            {n}
          </div>
        ))}
        <div className="flex justify-end gap-3 mt-6">
          <button className="btn" onClick={back}>
            工作空间
          </button>
          <button className="btn primary" onClick={close}>
            完成
          </button>
        </div>
      </>
    )
  return (
    <>
      <Title
        name={'恢复「' + plan.space.name + '」'}
        sub={
          plan.undo
            ? '仅撤销原窗口的位置和状态。已关闭的窗口不会被替换，程序将保持运行。'
            : '核对目标窗口和路径。缺失项默认跳过，只有本次确认的程序才会打开。'
        }
      />
      <div className="rows resolve-rows">
        {plan.slots.map(({ target, candidates }, i) => (
          <div key={i} className="resolve-row">
            <div className="flex items-center min-w-0 gap-3">
              <Icon path={target.app.path} size={29} />
              <div className="min-w-0">
                <b title={target.title} className="truncate block">
                  {target.title}
                </b>
                <p className="note">
                  {target.app.name} ·{' '}
                  {candidates.length
                    ? candidates.length + ' 个可选窗口'
                    : plan.undo
                      ? '原窗口已关闭'
                      : '未找到窗口'}
                </p>
              </div>
            </div>
            <select
              disabled={busy}
              aria-label={target.app.name}
              value={targets[i]}
              onChange={(e) => choose(targets.map((v, j) => (j === i ? e.target.value : v)))}
            >
              <option value="skip">跳过</option>
              {candidates.map((c) => (
                <option key={c.hwnd} value={c.hwnd}>
                  {c.title} ·{' '}
                  {c.minimized ? '已最小化' : c.maximized ? '已最大化' : c.rect.w + ' × ' + c.rect.h} · #
                  {c.hwnd}
                </option>
              ))}
              {!plan.undo && !candidates.length && <option value="launch">允许启动此应用</option>}
            </select>
            {!candidates.length && <code>{target.app.path}</code>}
          </div>
        ))}
      </div>
      {launches.length > 0 && (
        <p className="notice">
          {repeatedLaunch
            ? '每个程序只能启动一次，请将重复项改为跳过。'
            : '将打开 ' + launches.length + ' 个程序。请核对路径，撤销布局不会关闭这些程序。'}
        </p>
      )}
      {duplicate && (
        <div className="notice">
          <AlertCircle size={16} />
          同一窗口只能使用一次
        </div>
      )}
      <div className="flex justify-end gap-3 mt-5">
        <button className="btn" disabled={busy} onClick={back}>
          返回
        </button>
        <button
          className="btn primary"
          disabled={busy || duplicate || repeatedLaunch || targets.every((v) => v === 'skip')}
          onClick={() => commit(plan, targets)}
        >
          {launches.length ? '确认启动并恢复' : '确认恢复'} <ArrowRight size={16} />
        </button>
      </div>
    </>
  )
}
