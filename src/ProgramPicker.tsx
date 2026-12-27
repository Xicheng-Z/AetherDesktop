import { useEffect, useState } from 'react'
import { FolderOpen, Search, Plus, X } from 'lucide-react'
import { api, type Application, type Win, toast } from './bridge'
import { ListIcon } from './common'

type Entry = { app: Application; source: string }

export function ProgramPicker({ done, close }: { done: (win: Win) => void; close: () => void }) {
  const [entries, list] = useState<Entry[]>([])
  const [query, search] = useState('')
  const [busy, waiting] = useState(false)
  useEffect(() => {
    void api<Entry[]>('programs').then(list).catch(toast)
  }, [])
  useEffect(() => {
    const escape = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !e.isComposing) {
        e.stopPropagation()
        e.preventDefault()
        if (!busy) close()
      }
    }
    window.addEventListener('keydown', escape, true)
    return () => window.removeEventListener('keydown', escape, true)
  }, [close, busy])
  const q = query.toLowerCase().trim()
  const matches = entries.filter(({ app }) => app.name.toLowerCase().includes(q))
  async function select(path?: string) {
    if (busy) return
    waiting(true)
    try {
      const win = path
        ? await api<Win>('known_program', { path })
        : await api<Win | null>('pick_program')
      if (win) {
        close()
        done(win)
      }
    } catch (e) {
      toast(e)
    } finally {
      waiting(false)
    }
  }
  return (
    <div
      className="shade"
      onMouseDown={(e) => {
        if (!busy && e.target === e.currentTarget) close()
      }}
    >
      <div role="alertdialog" aria-label="选择程序" className="dialog programs">
        <div className="flex items-center gap-2">
          <h2 className="grow">选择程序</h2>
          <button className="icon-btn" disabled={busy} aria-label="关闭程序选择" onClick={close}>
            <X size={17} />
          </button>
        </div>
        <p>只保存启动入口。恢复布局时，缺失的程序仍需你确认才会打开。</p>
        <div className="filter-box">
          <Search size={16} />
          <input
            autoFocus
            type="text"
            aria-label="按程序名筛选"
            placeholder="查找固定、运行中和已安装的程序"
            maxLength={96}
            value={query}
            onChange={(e) => search(e.target.value)}
            onKeyDown={(e) => {
              if (!e.nativeEvent.isComposing && e.key === 'Enter' && matches.length === 1) {
                e.preventDefault()
                void select(matches[0].app.path)
              }
            }}
          />
        </div>
        <div className="win-scroll">
          {matches.map(({ app, source }) => (
            <button
              key={app.path}
              title={app.path}
              className="window-item"
              disabled={busy}
              onClick={() => select(app.path)}
            >
              <ListIcon path={app.path} size={24} />
              <span className="grow min-w-0">
                <b className="truncate block">{app.name}</b>
                <small className="truncate block muted">
                  {source} · {app.path.split('\\').slice(-2).join('\\')}
                </small>
              </span>
              <Plus size={15} />
            </button>
          ))}
          {!matches.length && <div className="empty">未找到程序，可直接选择本地 EXE</div>}
        </div>
        <div className="flex items-center justify-between">
          <span className="note">可用入口 {matches.length}</span>
          <button disabled={busy} className="btn primary" onClick={() => select()}>
            <FolderOpen size={15} />
            浏览本地程序
          </button>
        </div>
      </div>
    </div>
  )
}
