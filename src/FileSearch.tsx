import { useEffect, useState } from 'react'
import { FolderPlus, Folder, X, RefreshCw } from 'lucide-react'
import { api, toast } from './bridge'
import { Row, Switch } from './common'

type Report = {
  count: number
  scanning: boolean
  version: number
  drives: string[]
  elapsed_ms: number
  dirs: number
  partial_watch: boolean
  reused: boolean
  repaired: number
  cache_bytes: number
  cache_error: boolean
  fallback: boolean
  skipped: number
  options: { disabled: boolean; extra: string[]; folders_only: boolean }
  roots: string[]
}

export function useFileStatus() {
  const [status, set] = useState<Report>()
  useEffect(() => {
    let alive = true
    let timer = 0
    async function poll() {
      try {
        const v = await api<Report>('file_status')
        if (alive)
          set((prev) =>
            prev?.version === v.version &&
            prev.scanning === v.scanning &&
            prev.options.disabled === v.options.disabled &&
            prev.partial_watch === v.partial_watch &&
            prev.repaired === v.repaired &&
            prev.cache_bytes === v.cache_bytes &&
            prev.cache_error === v.cache_error &&
            prev.fallback === v.fallback &&
            prev.reused === v.reused &&
            prev.options.folders_only === v.options.folders_only
              ? prev
              : v,
          )
        if (alive) timer = window.setTimeout(poll, v.scanning ? 350 : 1400)
      } catch (e) {
        if (alive) toast(e)
      }
    }
    void poll()
    return () => {
      alive = false
      window.clearTimeout(timer)
    }
  }, [])
  return [status, set] as const
}

export function FileSearchSettings() {
  const [info, set] = useFileStatus()
  const [busy, wait] = useState(false)
  async function scope(action: string, path?: string) {
    if (busy) return
    wait(true)
    try {
      if (action === 'refresh') await api('file_scope', { action: 'refresh' })
      else await api('file_scope', { action, path })
      set(await api<Report>('file_status'))
    } catch (e) {
      toast(e)
    } finally {
      wait(false)
    }
  }
  const enabled = !!info && !info.options.disabled
  return (
    <>
      <h3 id="file-search-title">文件搜索</h3>
      <div className="rows">
        <Row
          label={
            enabled
              ? info.scanning
                ? '已收录 ' + info.count.toLocaleString() + ' 项 · 可边扫边搜'
                : '文件与文件夹 · ' + info.count.toLocaleString() + ' 项'
              : '搜索文件与文件夹'
          }
          note="按名称、拼音、首字母或扩展名查找。索引保存在本机，关闭文件搜索时清除。不读取文件内容。"
        >
          <Switch
            label="搜索文件与文件夹"
            disabled={!info || busy}
            value={enabled}
            onChange={(v) => scope(v ? 'enable' : 'disable')}
          />
        </Row>
        {enabled && (
          <>
            <Row
              label="扫描所有本地固定盘"
              note={
                info.options.folders_only
                  ? '仅搜索桌面、文档、下载、图片、音乐、视频和额外目录。'
                  : '优先索引常用目录，其他目录并行扫描。'
              }
            >
              <Switch
                label="扫描所有本地固定盘"
                disabled={busy}
                value={!info.options.folders_only}
                onChange={(v) => scope(v ? 'all' : 'personal')}
              />
            </Row>
            <div className="scan-info" aria-live="polite">
              <div>
                {info.drives.map((d) => (
                  <span className="scan-volume" key={d}>
                    {d.slice(0, 2)}
                  </span>
                ))}
                <span className="grow" />
                {info.scanning
                  ? info.reused
                    ? '核对变更'
                    : '首次扫描或重建'
                  : info.reused
                    ? '已复用索引'
                    : '已建立索引'}{' '}
                · {(info.elapsed_ms / 1000).toFixed(2)} 秒
              </div>
              <div className={'scan-progress' + (info.scanning ? ' scanning' : '')}>
                <i />
              </div>
              <div>
                {info.dirs.toLocaleString()} 个目录
                <span className="grow" />
                {info.count.toLocaleString()} 项可搜索
              </div>
              <div className="scan-cache">
                <span>
                  {info.cache_error
                    ? '缓存写入失败，暂用内存索引'
                    : info.cache_bytes
                      ? '本机缓存 · ' + (info.cache_bytes / 1048576).toFixed(1) + ' MiB'
                      : '正在准备本机缓存'}
                </span>
                <span className="grow" />
                {info.reused && (
                  <span>
                    {info.fallback ? '目录时间核对' : 'NTFS 变更日志'} · 补查{' '}
                    {info.repaired.toLocaleString()} 个目录
                  </span>
                )}
              </div>
            </div>
            <Row label="额外目录" note="新增目录或手动刷新会重建索引。正常启动自动复用缓存。">
              <button
                className="icon-btn"
                aria-label="刷新文件索引"
                title="刷新文件索引"
                disabled={busy || info.scanning}
                onClick={() => scope('refresh')}
              >
                <RefreshCw size={15} />
              </button>
              <button className="btn small" disabled={busy} onClick={() => scope('add')}>
                <FolderPlus size={15} />
                添加文件夹
              </button>
            </Row>
            {info.options.extra.map((p) => (
              <div className="file-scope" key={p}>
                <Folder size={15} />
                <span title={p} className="grow truncate">
                  {p}
                </span>
                <button
                  className="icon-btn"
                  title="从搜索范围移除，不删除文件"
                  aria-label="移除搜索目录"
                  disabled={busy}
                  onClick={() => scope('remove', p)}
                >
                  <X size={14} />
                </button>
              </div>
            ))}
          </>
        )}
      </div>
      {enabled && (
        <p className="file-hint">
          {info.partial_watch ? '部分目录的变更通知不完整，请手动刷新。' : ''}
          {info.skipped > 0 ? '有 ' + info.skipped + ' 个无法访问的目录。' : ''}
          跳过回收站、卷管理目录、链接及无权访问的位置。Ctrl + Enter 定位文件。
        </p>
      )}
    </>
  )
}
