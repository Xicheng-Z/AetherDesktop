import { useState, type KeyboardEvent } from 'react'
import { Key } from './common'
import { toast } from './bridge'
export function KeyRecorder({
  value,
  onSave,
  label = '更改快捷键',
}: {
  value: string
  onSave: (combo: string) => Promise<unknown>
  label?: string
}) {
  const [editing, edit] = useState(false)
  const [mods, setMods] = useState<string[]>([])
  const [base, setBase] = useState('Space')
  const modifiers = ['Ctrl', 'Alt', 'Shift', 'Win']
  const combination = [...modifiers.filter((m) => mods.includes(m)), base].join('+')
  function show() {
    const parts = (value || 'Ctrl+Alt+1').split('+')
    setBase(parts.pop() || 'Space')
    setMods(parts)
    edit(true)
  }
  function record(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault()
      e.stopPropagation()
      edit(false)
      return
    }
    if (!e.ctrlKey && !e.altKey && !e.metaKey) return
    const k =
      e.code === 'Space' || e.key === ' '
        ? 'Space'
        : (e.code.match(/^(?:Key|Digit)([A-Z0-9])$/)?.[1] ??
          (/^[a-z0-9]$/i.test(e.key) ? e.key.toUpperCase() : ''))
    if (!k) return
    e.preventDefault()
    e.stopPropagation()
    setBase(k)
    setMods(modifiers.filter((_, i) => [e.ctrlKey, e.altKey, e.shiftKey, e.metaKey][i]))
  }
  return (
    <>
      <button className="keyrec" title={label} aria-label={label} onClick={show}>
        {value ? <Key value={value} /> : '自定义'}
      </button>
      {editing && (
        <div
          className="shade"
          onMouseDown={(e) => {
            if (e.target === e.currentTarget) edit(false)
          }}
          onKeyDown={record}
          onKeyUp={(e) => e.stopPropagation()}
        >
          <div className="dialog" role="alertdialog">
            <h2>设置快捷键</h2>
            <p>点选修饰键与主键，也可以直接按下新组合键。已被其他程序占用的快捷键请用鼠标设置。</p>
            <div className="flex gap-2 mb-4">
              {modifiers.map((m) => (
                <button
                  key={m}
                  aria-pressed={mods.includes(m)}
                  className={'btn grow ' + (mods.includes(m) ? 'primary' : '')}
                  onClick={() => setMods(mods.includes(m) ? mods.filter((n) => n !== m) : [...mods, m])}
                >
                  {m}
                </button>
              ))}
            </div>
            <select
              aria-label="主键"
              className="w-full"
              autoFocus
              value={base}
              onChange={(e) => setBase(e.target.value)}
            >
              {['Space', ...'ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789'].map((k) => (
                <option value={k} key={k}>
                  {k === 'Space' ? '空格 · Space' : k}
                </option>
              ))}
            </select>
            <div className="my-5">
              <Key value={combination} />
            </div>
            <div className="flex justify-end gap-2">
              <button className="btn" onClick={() => edit(false)}>
                取消
              </button>
              <button
                className="btn primary"
                disabled={!mods.some((m) => m !== 'Shift')}
                onClick={() =>
                  onSave(combination)
                    .then(() => edit(false))
                    .catch(toast)
                }
              >
                保存键位
              </button>
            </div>
          </div>
        </div>
      )}
    </>
  )
}
