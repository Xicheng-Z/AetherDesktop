// One decoder per desktop. The renderer never receives a local path.
(() => {
  const call = (name, data) => window.__TAURI_INTERNALS__.invoke(name, data)
  let serial = 0
  let active
  window.refreshWall = async () => {
    const token = ++serial
    const info = await call('wall_payload')
    if (!info || token !== serial) return
    const { generation, revision, kind, paused } = info
    const url = 'http://aether-wall.localhost/current/' + generation
    let settled = false
    const status = (ok) => {
      if (token !== serial || (ok && settled)) return
      settled = true
      clearTimeout(timeout)
      void call('wall_status', { revision, ok })
    }
    const timeout = setTimeout(() => status(false), 16000)
    try {
      if (active?.generation !== generation) {
        if (active?.element instanceof HTMLVideoElement) {
          active.element.pause()
          active.element.removeAttribute('src')
          active.element.load()
        }
        active = { generation, element: null }
        document.body.replaceChildren()
      }
      if (kind === 'video') {
        let video = active.element
        if (!video) {
          video = document.createElement('video')
          video.muted = video.defaultMuted = video.loop = video.playsInline = true
          video.volume = 0
          video.preload = 'auto'
          active.element = video
          document.body.replaceChildren(video)
          video.src = url
        }
        video.onerror = () => status(false)
        video.onloadeddata = () => status(true)
        if (paused) video.pause()
        else await video.play()
        if (video.readyState >= 2) status(true)
        return
      }
      const img = active.element || new Image()
      if (!active.element) {
        img.src = url
        await img.decode()
        if (serial !== token) return
        active.element = img
      }
      if (paused && kind === 'gif') {
        const still = document.createElement('canvas')
        const scale = Math.min(1,Math.max(innerWidth*devicePixelRatio/img.naturalWidth,innerHeight*devicePixelRatio/img.naturalHeight))
        still.width = Math.max(1,Math.round(img.naturalWidth*scale))
        still.height = Math.max(1,Math.round(img.naturalHeight*scale))
        still.getContext('2d').drawImage(img,0,0,still.width,still.height)
        document.body.replaceChildren(still)
        active.element = null
        img.removeAttribute('src')
      } else document.body.replaceChildren(img)
      status(true)
    } catch {
      status(false)
    }
  }
  void window.refreshWall()
})()
