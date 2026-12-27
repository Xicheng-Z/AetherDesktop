import { lazy, Suspense, useState, useEffect } from 'react'
import {
  Layers3,
  PanelLeft,
  Maximize,
  MoveDiagonal,
  AppWindow,
  Images,
  SlidersHorizontal,
  RotateCcw,
  RefreshCw,
  X,
  Play,
  Plus,
  Combine,
  FlipHorizontal2,
  ArrowUpRight,
} from 'lucide-react'
import { api, useUI, windows, type Win, type Settings, prefs, toast, go } from './bridge'
import { Icon, Switch, Title } from './common'
import './stage.css'

const WallTuner = lazy(() => import('./WallTuner'))
const WallPicker = lazy(() => import('./WallPicker'))
const ids = [1, 2, 3, 4, 5]
export function Stage() {
  const data = useUI((s) => s.data)
  const stage = data.stage!
  const settings = data.profile.settings
  const [busy, wait] = useState(false)
  const [wallOpen, showWall] = useState(useUI((s) => s.route.path) === 'wallpaper')
  const [tuning, tune] = useState(false)
  const [engine, canTune] = useState(false)
  useEffect(() => {
    if (!wallOpen)
      void api<{ kind: string }>('wall_info')
        .then((r) => canTune(r.kind === 'engine'))
        .catch(() => canTune(false))
  }, [wallOpen])
  const [list, load] = useState<Win[]>([])
  const [extra, showExtra] = useState<Win[] | null>(null)
  const [independent, separate] = useState(false)
  const [filter, search] = useState('')
  const [chosen, choose] = useState<Record<number, number>>({})
  const [drag, hold] = useState<{ group: number; hwnd: number } | null>(null)
  const active = stage.active
  const automatic = settings.stageAuto
  const manualSession = !!active && !automatic
  const enabled = settings.stage && settings.workspace && !data.paused && !data.quiet
  const picking = enabled && !automatic && !active && !stage.recovery
  const windowsInStage = stage.groups.reduce((sum, group) => sum + group.windows.length, 0)
  async function change(patch: Partial<Settings>) {
    if (busy) return
    wait(true)
    try {
      await prefs(patch)
    } catch (e) {
      toast(e)
    } finally {
      wait(false)
    }
  }
  async function addWindow() {
    try {
      const live = await windows()
      showExtra(
        live.filter(
          (w) =>
            !stage.groups.some((g) =>
              g.windows.some((m) => m.hwnd === w.hwnd && m.pid === w.pid && m.born === w.born),
            ),
        ),
      )
    } catch (e) {
      toast(e)
    }
  }
  useEffect(() => {
    if (!extra) return
    const hide = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault()
        showExtra(null)
      }
    }
    document.addEventListener('keydown', hide)
    return () => document.removeEventListener('keydown', hide)
  }, [extra])
  const rows = list
    .filter((w) => chosen[w.hwnd])
    .map((window) => ({ window, group: chosen[window.hwnd] }))
  const matches = list.filter((w) =>
    (w.app.name + ' ' + w.title).toLowerCase().includes(filter.trim().toLowerCase()),
  )
  const groups = new Set(rows.map((m) => m.group))
  async function refresh() {
    try {
      const all = await windows()
      choose({})
      load(all)
    } catch (e) {
      toast(e)
    }
  }
  useEffect(() => {
    if (picking) void refresh()
    else {
      load([])
      choose({})
      search('')
    }
    if (!manualSession) showExtra(null)
  }, [picking, manualSession])
  async function command(action: string, group = 0, hwnd = 0) {
    if (busy) return
    wait(true)
    try {
      if (action === 'start') await api('stage_start', { members: rows })
      else await api('stage_change', { action, group, hwnd })
      if (action === 'end' && !stage.recovery) toast('已结束调度')
    } catch (e) {
      toast(e)
    } finally {
      wait(false)
    }
  }
  function assign(w: Win, group: number) {
    if (group && rows.filter((m) => m.group === group).length >= 4) return toast('每组最多 4 个窗口')
    if (group && !chosen[w.hwnd] && rows.length >= 12) return toast('最多加入 12 个窗口')
    choose({ ...chosen, [w.hwnd]: group })
  }
  function assignMatches(byApp: boolean) {
    const grouped = new Map<string, number>()
    const picks: Record<number, number> = {}
    for (const win of matches) {
      const path = byApp ? win.app.path.toLowerCase() : String(win.hwnd)
      if (!grouped.has(path)) grouped.set(path, grouped.size + 1)
      const n = grouped.get(path)!
      if (n <= 5 && Object.values(picks).filter((v) => v === n).length < 4) picks[win.hwnd] = n
      if (Object.keys(picks).length === 12) break
    }
    choose(picks)
  }
  const modeNote = manualSession
    ? '请先结束手动分组，再切换到自动管理。'
    : automatic
      ? '将当前屏幕的普通窗口按应用分组，切换时收起后台组。关闭后还原。'
      : '手动选择窗口和组号，未加入的窗口保持原位。'
  const preferences = [
    {
      label: '显示最近窗口',
      key: 'stageRecent',
      icon: PanelLeft,
      hint: settings.stageRecent ? '空间不足时收起' : '移至左缘展开',
    },
    {
      label: '铺满工作区',
      key: 'stageWide',
      icon: Maximize,
      hint: settings.stageWide ? '为侧栏和 Dock 留位' : '居中并保留边距',
    },
    {
      label: '窗口飞入飞出',
      key: 'stageFlight',
      icon: MoveDiagonal,
      hint: !settings.motion
        ? '动态效果已关闭'
        : settings.eco
          ? '节能模式下暂停'
          : settings.stageFlight
            ? '切组时缩放过渡'
            : '直接切换窗口',
    },
  ] as const
  return (
    <div className="staging" data-mode={automatic ? 'auto' : 'manual'}>
      <Title
        name="台前调度"
        sub={
          !settings.stage
            ? '开启后可在屏幕左侧预览和切换窗口组。'
            : settings.stageDesktop
              ? '双击背景打开启动器，右键管理分组。Ctrl + Alt + Shift + Q 完全退出。'
              : '点击左侧缩略图切组，右键管理窗口。'
        }
      >
        <Switch
          label="启用台前调度"
          disabled={busy}
          value={settings.stage}
          onChange={(stage) => void change({ stage })}
        />
      </Title>
      {!settings.workspace && (
        <button className="notice" onClick={() => go('settings', 'performance')}>
          请先启用工作空间
        </button>
      )}
      {stage.issue && (
        <div role="status" className="notice">
          {stage.issue}
        </div>
      )}
      {stage.recovery && (
        <div className="notice stage-retry">
          <span className="grow">仍有窗口待还原。可先返回桌面，稍后重试原布局。</span>
          <button className="btn" disabled={busy || data.paused} onClick={() => command('end')}>
            还原原布局
          </button>
        </div>
      )}
      <section className="stage-options" aria-label="调度选项">
        <div className="stage-pref stage-desktop" data-enabled={settings.stageDesktop}>
          <div className="stage-sample" aria-hidden="true">
            <i />
          </div>
          <div className="grow stage-desktop-copy">
            <strong>独立桌面</strong>
            <p className="note">
              {settings.stageDesktop
                ? automatic
                  ? '自动模式下背景铺满屏幕，覆盖任务栏，保留 Aether Dock。'
                  : '手动模式下也显示完整桌面，不必先选择窗口。'
                : '开启后，独立背景将覆盖任务栏并保留 Aether Dock。'}
              <br />
              关闭后回到原工作区，不修改 Windows 设置。
            </p>
          </div>
          {engine && (
            <button
              className="btn small stage-tune-open"
              aria-label="壁纸参数"
              disabled={busy}
              onClick={() => tune(true)}
            >
              <SlidersHorizontal size={14} />
              壁纸参数
            </button>
          )}
          <button
            className="btn small stage-wall-open"
            aria-label="更换背景"
            disabled={busy}
            onClick={() => showWall(true)}
          >
            <Images size={14} />
            更换背景
          </button>
          <Switch
            label="独立桌面"
            disabled={busy}
            value={settings.stageDesktop}
            onChange={(stageDesktop) => void change({ stageDesktop })}
          />
        </div>
        <div className="stage-pref stage-mode">
          <Layers3 size={18} className="accent" />
          <div className="grow">
            <strong>自动管理窗口</strong>
            <p className="note">{modeNote}</p>
          </div>
          <Switch
            label="自动管理窗口"
            disabled={busy || manualSession}
            value={automatic}
            onChange={(stageAuto) => void change({ stageAuto })}
          />
        </div>
        <div className="stage-choices">
          {preferences.map(({ label, key, icon: Symbol, hint }) => (
            <div key={key} className="stage-pref" title={hint}>
              <Symbol size={16} className="accent" />
              <div className="grow">
                <strong>{label}</strong>
                <p className="note">{hint}</p>
              </div>
              <Switch
                label={label}
                disabled={busy || !settings.stage || !settings.workspace}
                value={settings[key]}
                onChange={(value) => void change({ [key]: value })}
              />
            </div>
          ))}
        </div>
      </section>
      {tuning && (
        <Suspense fallback={null}>
          <WallTuner back={() => tune(false)} />
        </Suspense>
      )}
      {wallOpen && (
        <Suspense fallback={<div className="shade" role="alertdialog" aria-label="正在打开背景库" />}>
          <WallPicker close={() => showWall(false)} />
        </Suspense>
      )}
      {active ? (
        <>
          <div className="stage-controls">
            <strong>
              {stage.groups.length} 组 · {windowsInStage} 个窗口
            </strong>
            <span className="grow" />
            {manualSession && (
              <button className="btn" disabled={busy} onClick={addWindow}>
                <Plus size={14} />
                添加窗口
              </button>
            )}
            <button
              disabled={busy}
              className="btn"
              onClick={() => (automatic ? change({ stageAuto: false }) : command('end'))}
            >
              <RotateCcw size={15} />
              {automatic ? '停止自动并还原' : '结束并还原'}
            </button>
          </div>
          {manualSession && extra && (
            <div
              className="shade"
              onMouseDown={(e) => {
                if (e.target === e.currentTarget) showExtra(null)
              }}
            >
              <div className="dialog" role="alertdialog" aria-label="添加调度窗口">
                <h2>添加调度窗口</h2>
                <div className="stage-controls">
                  <span className="grow">添加为独立组</span>
                  <Switch label="添加为独立组" value={independent} onChange={separate} />
                </div>
                <div className="win-scroll">
                  {extra.map((w) => (
                    <button
                      key={w.hwnd}
                      title={w.app.path}
                      disabled={busy}
                      className="window-item"
                      onClick={async () => {
                        wait(true)
                        try {
                          await api('stage_enroll', { window: w, independent })
                          showExtra(null)
                        } catch (e) {
                          toast(e)
                        } finally {
                          wait(false)
                        }
                      }}
                    >
                      <Icon path={w.app.path} size={23} />
                      <span className="grow truncate">{w.title}</span>
                      <Plus size={16} />
                    </button>
                  ))}
                  {!extra.length && <p className="empty">没有其他窗口</p>}
                </div>
                <div className="flex items-center justify-between gap-3">
                  <span className="note">
                    {independent ? '加入后收起到左侧' : '加入后将与前台窗口并排'}
                  </span>
                  <button className="btn" onClick={() => showExtra(null)}>
                    取消
                  </button>
                </div>
              </div>
            </div>
          )}
          <div className="stage-groups">
            {stage.groups.map((g) => (
              <section
                key={g.id}
                className={
                  'stage-group ' +
                  (g.id === active ? 'front' : '') +
                  (g.id === active && drag ? ' accepting' : '')
                }
                data-group={g.id}
                onDragOver={(e) => {
                  if (g.id === active && drag && drag.group !== active) e.preventDefault()
                }}
                onDrop={(e) => {
                  if (g.id === active && drag && drag.group !== active) {
                    e.preventDefault()
                    void command('join', drag.group, drag.hwnd)
                    hold(null)
                  }
                }}
              >
                <header>
                  <Layers3 size={16} />
                  <strong className="grow truncate">
                    {automatic &&
                    g.windows.length &&
                    g.windows.every((w) => w.app.path === g.windows[0].app.path)
                      ? g.windows[0].app.name
                      : '第 ' + g.id + ' 组'}
                  </strong>
                  {g.id === active ? (
                    <span className="front-label">{drag ? '松开合组' : '前台'}</span>
                  ) : (
                    <button className="textbtn" disabled={busy} onClick={() => command('switch', g.id)}>
                      切换 <ArrowUpRight size={15} />
                    </button>
                  )}
                </header>
                {g.windows.map((w) => (
                  <div
                    className="member"
                    key={w.hwnd}
                    draggable={g.id !== active}
                    onDragStart={(e) => {
                      e.dataTransfer.setData('text/plain', 'Aether')
                      hold({ group: g.id, hwnd: w.hwnd })
                    }}
                    onDragEnd={() => hold(null)}
                  >
                    <Icon path={w.app.path} size={23} />
                    <span className="grow min-w-0">
                      <b className="truncate block" title={w.title}>
                        {w.title}
                      </b>
                      <small>{w.app.name}</small>
                    </span>
                    {g.id !== active && (
                      <button
                        className="icon-btn"
                        title="加入前台组"
                        disabled={busy}
                        onClick={() => command('join', g.id, w.hwnd)}
                      >
                        <Combine size={16} />
                      </button>
                    )}
                    {g.windows.length > 1 && (
                      <button
                        className="icon-btn"
                        title="拆到独立组"
                        disabled={busy}
                        onClick={() => command('split', g.id, w.hwnd)}
                      >
                        <FlipHorizontal2 size={16} />
                      </button>
                    )}
                  </div>
                ))}
              </section>
            ))}
          </div>
          <p className="detail-line">
            拖入缩略图或按住 Shift 点击合组。把前台窗口的标题栏拖到左侧松开可拆组。
          </p>
        </>
      ) : enabled && automatic && !stage.recovery ? (
        <div className="stage-waiting" role="status">
          <AppWindow size={28} className="accent" />
          <strong>正在等待可管理的窗口</strong>
          <span>打开普通应用窗口后，Aether 会自动分组，无需手动添加。</span>
        </div>
      ) : picking ? (
        <>
          <div className="stage-controls">
            <strong>选择参与调度的窗口</strong>
            <span className="grow" />
            <button className="textbtn" onClick={() => assignMatches(false)}>
              逐窗分组
            </button>
            <button className="textbtn" onClick={() => assignMatches(true)}>
              按应用分组
            </button>
            <button title="清空分组" className="icon-btn" onClick={() => choose({})}>
              <X size={15} />
            </button>
            <button title="刷新窗口" className="icon-btn" onClick={refresh}>
              <RefreshCw size={15} />
            </button>
          </div>
          <div className="stage-picker">
            <input
              aria-label="筛选窗口"
              className="field"
              placeholder="按应用或窗口标题筛选"
              value={filter}
              onChange={(e) => search(e.target.value)}
            />
            <div className="stage-entries">
              {matches.map((w) => (
                <label key={w.hwnd} className="member" title={w.app.path}>
                  <Icon path={w.app.path} size={25} />
                  <span className="grow min-w-0">
                    <b className="truncate block">{w.title}</b>
                    <small>{w.app.name}</small>
                  </span>
                  <select
                    aria-label={'分组 · ' + w.title}
                    disabled={busy}
                    value={chosen[w.hwnd] || 0}
                    onChange={(e) => assign(w, +e.target.value)}
                  >
                    <option value={0}>不加入</option>
                    {ids.map((n) => (
                      <option key={n} value={n}>
                        第 {n} 组
                      </option>
                    ))}
                  </select>
                </label>
              ))}
              {!matches.length && <div className="empty">没有匹配的窗口</div>}
            </div>
          </div>
          <div className="stage-controls">
            <span className="grow muted text-xs">
              {rows.length} 个窗口 · {groups.size} 组{groups.size < 2 ? '，至少两组' : ''}
            </span>
            <button
              className="btn primary"
              disabled={busy || groups.size < 2}
              onClick={() => command('start')}
            >
              <Play size={15} />
              开始调度
            </button>
          </div>
          <p className="detail-line">
            开始后仅排列前台组，其他已选窗口最小化。结束时还原，未选窗口保持原位。
          </p>
        </>
      ) : null}
    </div>
  )
}
