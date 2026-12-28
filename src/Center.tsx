import { FileSearchSettings } from './FileSearch'
import { ProgramPicker } from './ProgramPicker'
import { useState, useEffect } from 'react'
import { KeyRecorder } from './KeyRecorder'
import {
  Layers3,
  SwatchBook,
  Keyboard,
  PanelsTopLeft,
  Gauge,
  Database,
  Info,
  Power,
  Pause,
  Play,
  Sun,
  Moon,
  Monitor,
  MonitorUp,
  Check,
  RotateCcw,
  RefreshCw,
  Upload,
  Download,
  FolderOpen,
  ShieldCheck,
  TriangleAlert,
  Search,
  Undo2,
  SquareStack,
  MousePointer2,
  LayoutGrid,
  ArrowLeft,
  ArrowRight,
  PinOff,
  Plus,
  PanelLeft,
} from 'lucide-react'
import {
  pin,
  type Win,
  useUI,
  go,
  api,
  prefs,
  ctl,
  toast,
  resetIcons,
  begin,
  binding,
  type Settings,
} from './bridge'
import { Icon, Close, Key, Row, Switch, Title, Confirm } from './common'
import { Stage } from './Stage'
import { Spaces, Resolve } from './Spaces'

const nav = [
  ['spaces', '工作空间', Layers3],
  ['stage', '台前调度', PanelLeft],
  ['look', '外观', SwatchBook],
  ['dock', 'Dock', PanelsTopLeft],
  ['keys', '快捷键', Keyboard],
  ['performance', '性能与模块', Gauge],
  ['data', '数据与备份', Database],
  ['about', '关于', Info],
] as const
type Section = (typeof nav)[number][0]
function update(s: Partial<Settings>) {
  void prefs(s).catch(toast)
}
export function Center() {
  const { page, path } = useUI((s) => s.route)
  const data = useUI((s) => s.data),
    s = data.profile.settings
  const [tab, tabTo] = useState<Section>(
    path === 'files'
      ? 'performance'
      : path === 'wallpaper'
        ? 'stage'
        : page === 'spaces' || page === 'restore'
          ? 'spaces'
          : (nav.find((v) => v[0] === path)?.[0] ?? 'look'),
  )
  const [resolving, resolve] = useState(page === 'restore')
  const [exit, setExit] = useState(false)
  function change(value: Section) {
    if (!window.dispatchEvent(new Event('editor-leave', { cancelable: true }))) return
    resolve(false)
    tabTo(value)
  }
  useEffect(() => {
    if (path === 'files' && tab === 'performance')
      document.getElementById('file-search-title')?.scrollIntoView({ block: 'start' })
  }, [path, tab])
  const paused = data.paused
  return (
    <div className="center">
      <aside>
        <div className="signature" data-tauri-drag-region="">
          <img src="/aether.svg" width={36} alt="" />
          <div>
            <b>Aether</b>
            <small>Desktop</small>
          </div>
        </div>
        <button className="quick-search" onClick={() => go('launcher')} disabled={!s.launcher || paused}>
          <Search size={15} />
          启动器
          <span className="grow" />
          <span>{data.keys.launcher.replace('Space', '空格')}</span>
        </button>
        <nav>
          {nav.map(([k, label, I], i) => (
            <div key={k}>
              {(i === 2 || i === 6) && <div className="divider" />}
              <button
                title={label}
                aria-label={label}
                data-section={k}
                aria-current={k === tab}
                onClick={() => change(k)}
              >
                {k === tab && <i />}
                <I size={17} />
                {label}
              </button>
            </div>
          ))}
        </nav>
        <div className="grow" />
        <div className="sidebar-footer">
          <button className="pause" onClick={() => ctl(data.quiet ? 'wake' : 'pause')}>
            {paused || data.quiet ? <Play size={16} /> : <Pause size={15} />}{' '}
            {data.quiet ? '退出专注' : paused ? '恢复增强' : '暂停增强'}
          </button>
          <button
            title="完全退出"
            aria-label="完全退出"
            className="icon-btn"
            onClick={() => setExit(true)}
          >
            <Power size={16} />
          </button>
        </div>
      </aside>
      <div className="pane">
        <div className="bar" data-tauri-drag-region="">
          <div className="flex items-center gap-2">
            <span className={'dot ' + (paused ? 'paused' : '')} />
            {paused ? '已暂停' : data.quiet ? '专注模式' : '运行中'}
          </div>
          <button
            className="btn small back-desktop"
            aria-label="返回桌面"
            title="开启独立桌面并收起设置，保留自动或手动分组偏好"
            onClick={() => {
              if (window.dispatchEvent(new Event('editor-leave', { cancelable: true })))
                void ctl('desktop')
            }}
          >
            <MonitorUp size={14} />
            返回桌面
          </button>
          <Close />
        </div>
        <div key={tab} className="pageContent">
          {(data.recovery || paused || data.quiet) && (
            <button className="notice" onClick={() => ctl(data.quiet ? 'wake' : 'pause')}>
              <TriangleAlert size={16} />
              {data.recovery ||
                (paused ? '增强功能已暂停，点击恢复' : '专注模式已隐藏 Dock 和台前调度，点击退出')}
            </button>
          )}
          {tab === 'spaces' ? (
            resolving ? (
              <Resolve back={() => resolve(false)} />
            ) : (
              <Spaces />
            )
          ) : tab === 'stage' ? (
            <Stage />
          ) : tab === 'look' ? (
            <Appearance />
          ) : tab === 'dock' ? (
            <DockPrefs />
          ) : tab === 'keys' ? (
            <Shortcuts />
          ) : tab === 'performance' ? (
            <Performance />
          ) : tab === 'data' ? (
            <Data />
          ) : (
            <About />
          )}
        </div>
      </div>
      {exit && (
        <Confirm
          title="完全退出 Aether？"
          note={
            data.stage?.active
              ? '退出时会尝试还原参与台前调度的原窗口。其他应用将保持运行。'
              : 'Dock、侧栏、托盘和全局快捷键将关闭。已打开的应用及其布局会保留。'
          }
          confirm="退出"
          onYes={() => ctl('exit')}
          onNo={() => setExit(false)}
        />
      )}
    </div>
  )
}
function Appearance() {
  const data = useUI((s) => s.data),
    s = data.profile.settings
  return (
    <>
      <Title name="外观" sub="选择桌面材质与交互动效。" />
      <h3>颜色模式</h3>
      <div className="themes">
        {(
          [
            ['system', '跟随系统', Monitor],
            ['light', '浅色', Sun],
            ['dark', '深色', Moon],
          ] as const
        ).map(([value, label, I]) => (
          <button
            key={value}
            className={'theme ' + value}
            aria-pressed={value === s.theme}
            onClick={() => update({ theme: value })}
          >
            <div className="sample">
              <div className="sample-window">
                <div className="sample-side">
                  <b />
                  <i />
                  <i />
                </div>
                <div className="sample-body">
                  <b />
                  <i />
                  <i />
                </div>
              </div>
              <span>
                <i />
                <i />
                <i />
                <i />
              </span>
            </div>
            <label>
              <I size={16} />
              {label}
              <span className="grow" />
              {s.theme === value && <Check className="accent" size={17} />}
            </label>
          </button>
        ))}
      </div>
      <h3>桌面体验</h3>
      <div className="rows">
        <Row label="静态磨砂" note="下次显示时取覆盖区域的低分辨率颜色并模糊，不保存。节能时停用。">
          <Switch label="静态磨砂" value={s.frost} onChange={(frost) => update({ frost })} />
        </Row>
        <Row label="动态效果" note="启用悬停和界面切换动效，节能时自动减少。">
          <Switch label="动态效果" value={s.motion} onChange={(motion) => update({ motion })} />
        </Row>
        <Row label="登录后启动" note="仅为当前用户启动 Aether，默认关闭。">
          <Switch label="登录后启动" value={data.autostart} onChange={() => ctl('startup')} />
        </Row>
      </div>
      <div className="detail-line">
        <ShieldCheck size={16} />
        使用系统亚克力材质。实际透明度取决于 Windows 的视觉效果设置。
      </div>
    </>
  )
}
function Slider({
  label,
  field,
  min,
  max,
  unit,
}: {
  label: string
  field: 'size' | 'opacity' | 'offset' | 'margin'
  min: number
  max: number
  unit: string
}) {
  const v = useUI((s) => s.data.profile.settings[field])
  const [temp, setTemp] = useState(v)
  useEffect(() => setTemp(v), [v])
  function save() {
    if (temp !== v) update({ [field]: temp })
  }
  return (
    <Row label={label}>
      <div className="slider">
        <input
          type="range"
          aria-label={label}
          min={min}
          max={max}
          value={temp}
          onChange={(e) => setTemp(+e.target.value)}
          onPointerUp={save}
          onKeyUp={save}
          onBlur={save}
        />
        <output>
          {temp}
          {unit}
        </output>
      </div>
    </Row>
  )
}
function DockPrefs() {
  const [program, showProgram] = useState(false)
  const data = useUI((s) => s.data),
    s = data.profile.settings
  return (
    <>
      <Title name="Dock" sub="独立桌面中贴近屏幕底边，其他全屏应用出现时让开。">
        <Switch label="启用 Dock" value={s.dock} onChange={(dock) => update({ dock })} />
      </Title>
      <div className="rows">
        <Row label="显示器">
          <select
            aria-label="Dock 显示器"
            value={s.monitor}
            onChange={(e) => update({ monitor: e.target.value })}
          >
            <option value="">跟随主显示器</option>
            {data.screens.map((m, i) => (
              <option value={m.id === s.monitor ? m.id : m.device || m.id} key={m.id}>
                屏幕 {i + 1} · {m.bounds.w} × {m.bounds.h} · {Math.round((m.dpi / 96) * 100)}%
              </option>
            ))}
            {s.monitor && !data.screens.some((m) => m.id === s.monitor || m.device === s.monitor) && (
              <option value={s.monitor}>已断开 · 临时使用主屏</option>
            )}
          </select>
        </Row>
        <Row label="隐藏方式" note="收起后，将指针移到细条上展开。">
          <select
            aria-label="隐藏方式"
            value={s.hide}
            onChange={(e) => update({ hide: e.target.value })}
          >
            <option value="never">保持显示</option>
            <option value="smart">窗口遮挡时隐藏</option>
            <option value="always">自动隐藏</option>
          </select>
        </Row>
      </div>
      <h3>尺寸与位置</h3>
      <div className="rows">
        <Slider label="图标大小" field="size" min={28} max={64} unit=" px" />
        <Slider label="背景不透明度" field="opacity" min={20} max={100} unit="%" />
        <Slider label="底部间距" field="margin" min={0} max={80} unit=" px" />
        <Slider label="水平偏移" field="offset" min={-100} max={100} unit="%" />
      </div>
      <div className="detail-line">
        <MousePointer2 size={15} />
        右键固定或拖动排序。固定的程序也能从启动器搜索。
      </div>
      <div className="pin-title">
        <h3>固定应用 · {data.profile.pins.length}</h3>
        <button
          className="btn small"
          disabled={data.profile.pins.length >= 80}
          onClick={() => showProgram(true)}
        >
          <Plus size={14} />
          固定程序
        </button>
      </div>
      {program && (
        <ProgramPicker
          close={() => showProgram(false)}
          done={async (choice: Win) => {
            if (data.profile.pins.some((p) => p.path.toLowerCase() === choice.app.path.toLowerCase())) {
              toast('此应用已固定')
              return
            }
            if (await pin(choice.app.path, data.profile.pins.length)) toast('已固定到 Dock')
          }}
        />
      )}
      {data.profile.pins.length > 0 && (
        <div className="rows pins">
          {data.profile.pins.map((item, i) => (
            <div key={item.path} className="pin-row">
              <Icon path={item.path} size={22} />
              <span className="grow truncate" title={item.path}>
                {item.name}
              </span>
              <button
                className="icon-btn"
                title="向前移动"
                disabled={i === 0}
                onClick={() => pin(item.path, i - 1)}
              >
                <ArrowLeft size={15} />
              </button>
              <button
                className="icon-btn"
                title="向后移动"
                disabled={i === data.profile.pins.length - 1}
                onClick={() => pin(item.path, i + 1)}
              >
                <ArrowRight size={15} />
              </button>
              <button className="icon-btn" title="取消固定" onClick={() => pin(item.path, -1)}>
                <PinOff size={15} />
              </button>
            </div>
          ))}
        </div>
      )}
    </>
  )
}
function Shortcuts() {
  const {
    profile: { settings: s, spaces },
    keys,
    paused,
  } = useUI((s) => s.data)
  return (
    <>
      <Title name="快捷键" sub="点击键位进行更改，Esc 取消。">
        <button className="btn" onClick={() => ctl('reset-keys')}>
          <RotateCcw size={15} />
          恢复默认键位
        </button>
      </Title>
      <div className="rows">
        <Row
          label="超级启动器"
          note={
            paused ? '已暂停' : s.launcher ? '生效键位 · ' + (keys.launcher || '未注册') : '模块已关闭'
          }
        >
          <KeyRecorder
            label="启动器主键"
            value={s.hotkey}
            onSave={(combo) => prefs({ hotkey: combo })}
          />
        </Row>
        <Row label="备用启动器快捷键" note="主键位冲突时自动尝试。">
          <KeyRecorder
            label="启动器备用键"
            value={s.fallback}
            onSave={(combo) => prefs({ fallback: combo })}
          />
        </Row>
        <Row
          label="切换工作空间"
          note={
            paused ? '已暂停' : s.workspace ? '生效键位 · ' + (keys.switch || '未注册') : '模块已关闭'
          }
        >
          <KeyRecorder
            label="工作空间选择器键"
            value={s.switchKey}
            onSave={(combo) => prefs({ switchKey: combo })}
          />
        </Row>
        <Row
          label="紧急退出"
          note={keys.emergency ? '固定键位，暂停时仍生效。' : '注册失败，请从托盘退出。'}
        >
          <Key value="Ctrl+Alt+Shift+Q" />
        </Row>
      </div>
      {keys.problems.map((p) => (
        <div className="notice" key={p}>
          <TriangleAlert size={16} />
          {p}
        </div>
      ))}
      <h3>直接恢复工作空间</h3>
      <div className="rows">
        {spaces.map((sp) => (
          <Row
            key={sp.id}
            label={sp.name}
            note={
              !binding(sp)
                ? '未绑定'
                : paused || !s.workspace
                  ? '已暂停'
                  : keys.direct.includes(sp.id)
                    ? '已生效'
                    : '未注册'
            }
          >
            {binding(sp) && (
              <button
                className="textbtn"
                title={'解除绑定 · ' + sp.name}
                onClick={() => void api('space_key', { id: sp.id, key: '' }).catch(toast)}
              >
                解除
              </button>
            )}
            <KeyRecorder
              label={'快捷键 · ' + sp.name}
              value={binding(sp)}
              onSave={(key) => api('space_key', { id: sp.id, key })}
            />
          </Row>
        ))}
        {!spaces.length && (
          <Row label="新建工作空间后，可在此分配独立快捷键。">
            <button className="textbtn" onClick={() => go('spaces')}>
              工作空间
            </button>
          </Row>
        )}
      </div>
      <h3>启动器内</h3>
      <div className="linekeys">
        <Key value="↑+↓" />
        选择 <Key value="Enter" />
        执行 <Key value="Esc" />
        关闭
      </div>
    </>
  )
}
function Performance() {
  const data = useUI((s) => s.data),
    s = data.profile.settings
  const modules = [
    ['dock', '悬浮 Dock', '显示固定与运行中的应用。'],
    ['launcher', '超级启动器', '搜索本地应用、文件、文件夹、系统设置和工作空间。'],
    ['workspace', '工作空间', '记录与恢复布局。关闭此模块也会停用台前调度。'],
  ] as const
  return (
    <>
      <Title name="性能与模块" sub="按需启用。关闭模块会保留已保存的配置。" />
      <div className="rows">
        <Row
          label="硬件加速"
          note={
            data.hardware !== s.hardware
              ? '完全退出后重新启动以应用更改。'
              : s.hardware
                ? '使用 WebView2 默认的 GPU 渲染。'
                : '使用软件渲染以减少内存占用。'
          }
        >
          <Switch label="硬件加速" value={s.hardware} onChange={(hardware) => update({ hardware })} />
        </Row>
        <Row label="节能模式" note="合并更多窗口事件，减少过渡动画。">
          <Switch label="节能模式" value={s.eco} onChange={(eco) => update({ eco })} />
        </Row>
      </div>
      <h3>桌面模块</h3>
      <div className="rows">
        {modules.map(([k, label, note]) => (
          <Row key={k} label={label} note={note}>
            <button
              className="icon-btn"
              title={'重新加载' + label}
              onClick={async () => {
                try {
                  if (k === 'dock') resetIcons()
                  await api('control', { action: 'reload-' + k })
                  toast(label + '已重新加载')
                } catch (e) {
                  toast(e)
                }
              }}
            >
              <RefreshCw size={15} />
            </button>
            <Switch label={label} value={s[k]} onChange={(on) => update({ [k]: on })} />
          </Row>
        ))}
      </div>
      <FileSearchSettings />
      <h3>应用索引</h3>
      <div className="rows">
        <Row
          label={data.indexing ? '正在建立索引…' : '已索引 ' + data.indexed + ' 个入口'}
          note="开始菜单变更时自动更新，其他来源可手动刷新。"
        >
          <button className="btn" disabled={data.indexing} onClick={() => ctl('reindex')}>
            <RefreshCw size={15} />
            更新索引
          </button>
        </Row>
      </div>
    </>
  )
}
function Data() {
  const data = useUI((s) => s.data)
  const [action, ask] = useState('')
  const copy: Record<string, [string, string, string]> = {
    import: [
      '导入配置？',
      '仅导入可信的 Aether 文件。设置、固定应用和工作空间将被覆盖，原配置自动备份。导入不会启动程序，但可能开启窗口自动管理。',
      '选择文件',
    ],
    export: ['导出配置？', '文件包含应用路径、窗口标题和布局。请妥善保管，避免公开分享。', '选择位置'],
    reset: [
      '恢复默认配置？',
      '将重置外观、快捷键、模块、开机启动和固定应用，并开启窗口自动管理。保留工作空间与使用记录。',
      '恢复默认',
    ],
    clear: ['清除使用记录？', '清空本地搜索的使用次数与最近记录，不影响 Windows 历史。', '清除'],
  }
  async function act() {
    const value = action
    ask('')
    try {
      if (['export', 'import'].includes(value)) {
        const done = await api<boolean>('transfer', { export: value === 'export' })
        if (done) toast(value === 'export' ? '配置已导出' : '配置已导入')
      } else {
        await api('control', { action: value })
        toast('操作完成')
      }
    } catch (e) {
      toast(e)
    }
  }
  return (
    <>
      <Title name="数据与备份" sub="设置、窗口快照和使用记录保存在本机。" />
      <div className="rows">
        <Row label="迁移配置" note="包含固定应用、快捷键和工作空间。">
          <button className="btn" onClick={() => ask('import')}>
            <Download size={15} />
            导入
          </button>
          <button className="btn" onClick={() => ask('export')}>
            <Upload size={15} />
            导出
          </button>
        </Row>
        <Row
          label="存储位置"
          note={
            <span className="ellipsis" title={data.dir}>
              {data.dir}
            </span>
          }
        >
          <button className="btn" onClick={() => ctl('folder')}>
            <FolderOpen size={15} />
            打开目录
          </button>
        </Row>
        <Row label="搜索记录" note="按使用次数和最近时间排序。">
          <button className="btn" onClick={() => ask('clear')}>
            清除记录
          </button>
        </Row>
      </div>
      <h3>恢复</h3>
      <div className="rows">
        <Row
          label="上一次布局"
          note={
            data.stage?.active && !data.profile.settings.stageAuto
              ? '请先结束手动分组，再还原上一次布局。'
              : data.profile.settings.stage && data.profile.settings.stageAuto
                ? '还原时将停止自动调度，并切换为手动分组。'
                : '复原上一次切换前受管理窗口的位置。'
          }
        >
          <button
            disabled={
              !data.undo ||
              data.paused ||
              !data.profile.settings.workspace ||
              (!!data.stage?.active && !data.profile.settings.stageAuto)
            }
            className="btn"
            onClick={() => begin('undo')}
          >
            <Undo2 size={15} />
            恢复布局
          </button>
        </Row>
        <Row label="默认配置" note="保留已保存的工作空间。">
          <button className="btn" onClick={() => ask('reset')}>
            <RotateCcw size={15} />
            恢复默认
          </button>
        </Row>
      </div>
      <p className="detail-line">每次配置变更前，都会将上一版保存在 backup.sqlite3。</p>
      {action && (
        <Confirm
          title={copy[action][0]}
          note={copy[action][1]}
          confirm={copy[action][2]}
          danger={action === 'reset' || action === 'clear'}
          onNo={() => ask('')}
          onYes={act}
        />
      )}
    </>
  )
}
function About() {
  return (
    <>
      <Title name="关于" />
      <div className="aboutBrand">
        <img src="/aether.svg" width="74" />
        <div>
          <h1>Aether Desktop</h1>
          <p>0.1.9　·　Windows 11 x64　·　MIT</p>
        </div>
      </div>
      <div className="rows">
        <Row label="桌面共存" note="独立桌面覆盖系统任务栏，暂停后恢复 Windows 桌面。">
          <ShieldCheck className="accent" size={21} />
        </Row>
        <Row
          label="布局快照"
          note="保存应用窗口的位置与显示状态。不会读取或恢复文档内容、网页标签及未保存的编辑。"
        >
          <SquareStack size={20} />
        </Row>
        <Row label="系统托盘" note="左键打开设置，右键可暂停增强或完全退出。">
          <LayoutGrid size={20} />
        </Row>
      </div>
      <p className="detail-line">使用 Rust、Tauri、WebView2 与 React 构建。第三方许可随发行包提供。</p>
    </>
  )
}
