(() => {
  const api = typeof browser !== 'undefined' ? browser : chrome
  const seen = new Map()
  const attachedVideos = new WeakSet()
  const lang = (navigator.language || 'en').toLowerCase()
  const buttonText = lang.startsWith('ar') ? 'تنزيل الفيديو' : lang.startsWith('fr') ? 'Télécharger la vidéo' : 'Download video'
  const addedText = lang.startsWith('ar') ? 'تمت الإضافة ✓' : lang.startsWith('fr') ? 'Ajouté ✓' : 'Added ✓'
  let activeVideo = null
  let hideTimer = null
  let overlayButton = null

  const classify = (raw, mime = '') => {
    if (!raw || /^(blob:|data:)/i.test(raw)) return null
    try {
      const url = new URL(raw, location.href)
      if (!['http:', 'https:'].includes(url.protocol)) return null
      const path = url.pathname.toLowerCase(), type = mime.toLowerCase()
      if (path.endsWith('.m3u8') || type.includes('mpegurl')) return 'hls'
      if (path.endsWith('.mpd') || type.includes('dash+xml')) return 'dash'
      if (/\.(mp4|m4v|webm|mov|mkv|avi|ogv)$/i.test(path)) return 'video'
      if (/^video\/(mp4|webm|quicktime|x-matroska)/.test(type) && !/(segment|chunk|frag|\.m4s|\.ts)(\b|$)/i.test(path)) return 'video'
    } catch {}
    return null
  }

  const details = video => ({
    title:document.title || '',
    page_url:location.href,
    poster:video?.poster || '',
    width:video?.videoWidth || 0,
    height:video?.videoHeight || 0,
    duration:Number.isFinite(video?.duration) ? video.duration : 0,
    subtitles:[...(video?.textTracks || [])].map(track => ({kind:track.kind, language:track.language, label:track.label, mode:track.mode})),
    audio_tracks:video?.audioTracks ? [...video.audioTracks].map(track => ({language:track.language, label:track.label, enabled:track.enabled})) : []
  })

  const report = (raw, mime = '', extra = {}, video = null) => {
    const media_type = extra.media_type || classify(raw, mime)
    if (!media_type || !raw) return
    let url
    try { url = new URL(raw, location.href).href } catch { return }
    const current = seen.get(url) || {}
    const item = {...current, ...details(video), ...extra, url, media_type, mime:mime || extra.mime || '', referer:location.href, title:extra.title || document.title || ''}
    seen.set(url, item)
    try {
      const pending = api.runtime.sendMessage({type:'media-detected', ...item})
      if (pending?.catch) pending.catch(() => {})
    } catch {}
    if (activeVideo) positionOverlay()
  }

  const chooseCandidate = video => {
    const current = video?.currentSrc || video?.src
    const currentType = classify(current)
    if (currentType) return {url:new URL(current, location.href).href, media_type:currentType, ...details(video), referer:location.href}
    const recent = [...seen.values()].filter(item => item.media_type === 'hls' || item.media_type === 'dash' || item.media_type === 'video')
    return recent.find(item => item.height === video?.videoHeight) || recent[0] || null
  }

  const ensureOverlay = () => {
    if (overlayButton) return
    const host = document.createElement('div')
    host.id = 'tarik-video-download-overlay'
    host.style.cssText = 'position:fixed;z-index:2147483647;display:none;pointer-events:auto'
    const shadow = host.attachShadow({mode:'closed'})
    const button = document.createElement('button')
    button.type = 'button'; button.textContent = buttonText
    button.style.cssText = 'all:initial;display:block;padding:10px 14px;border-radius:10px;background:#68e0d2;color:#092026;font:700 13px/1.2 Segoe UI,Arial,sans-serif;box-shadow:0 5px 24px #0008;cursor:pointer;white-space:nowrap'
    button.addEventListener('click', async () => {
      const item = chooseCandidate(activeVideo)
      if (!item) return
      button.disabled = true; button.textContent = '…'
      try {
        const result = await api.runtime.sendMessage({type:'download-captured-media', ...item})
        if (!result?.ok) throw new Error(result?.error || 'Could not reach Tarik\'s Downloader')
        button.textContent = addedText
      } catch { button.textContent = buttonText }
      setTimeout(() => { button.textContent = buttonText; button.disabled = false }, 1600)
    })
    shadow.append(button); document.documentElement.append(host)
    overlayButton = {host, button}
    host.addEventListener('mouseenter', () => { if (hideTimer) clearTimeout(hideTimer) })
    host.addEventListener('mouseleave', scheduleHide)
  }

  function scheduleHide() {
    clearTimeout(hideTimer)
    hideTimer = setTimeout(() => { if (overlayButton) overlayButton.host.style.display = 'none'; activeVideo = null }, 260)
  }
  function positionOverlay() {
    if (!activeVideo || !overlayButton) return
    const item = chooseCandidate(activeVideo), rect = activeVideo.getBoundingClientRect()
    if (!item || rect.width < 80 || rect.height < 50 || rect.bottom < 0 || rect.top > innerHeight) { overlayButton.host.style.display = 'none'; return }
    overlayButton.host.style.display = 'block'
    overlayButton.host.style.left = `${Math.max(8, Math.min(innerWidth - 160, rect.right - 150))}px`
    overlayButton.host.style.top = `${Math.max(8, Math.min(innerHeight - 52, rect.bottom - 52))}px`
  }
  const attachVideo = video => {
    if (attachedVideos.has(video)) return
    attachedVideos.add(video)
    video.addEventListener('mouseenter', () => { clearTimeout(hideTimer); activeVideo = video; ensureOverlay(); positionOverlay() })
    video.addEventListener('mouseleave', scheduleHide)
    video.addEventListener('loadedmetadata', () => { report(video.currentSrc || video.src, '', {}, video); positionOverlay() })
    video.addEventListener('emptied', () => { if (activeVideo === video) positionOverlay() })
  }
  const scan = () => {
    document.querySelectorAll('video').forEach(video => {
      attachVideo(video)
      report(video.currentSrc || video.src, '', {}, video)
      video.querySelectorAll('source').forEach(source => report(source.src, source.type || '', {}, video))
    })
    try { performance.getEntriesByType('resource').forEach(entry => report(entry.name)) } catch {}
  }
  window.addEventListener('message', event => {
    if (event.source !== window) return
    if (event.data?.source === 'tarik-video-hook') report(event.data.url, event.data.mime || '', event.data)
    if (event.data?.source === 'tarik-video-manifest') {
      const base = seen.get(event.data.url) || {url:event.data.url, media_type:event.data.media_type, referer:location.href, title:document.title}
      report(event.data.url, '', {...base, variants:event.data.variants || [], tracks:event.data.tracks || []})
    }
  })
  const inject = () => {
    const script = document.createElement('script')
    script.src = api.runtime.getURL('page-hook.js')
    script.onload = () => script.remove()
    ;(document.documentElement || document.head).append(script)
  }
  const start = () => {
    if (!document.documentElement) { document.addEventListener('DOMContentLoaded', start, {once:true}); return }
    inject(); scan()
    new MutationObserver(scan).observe(document.documentElement, {childList:true, subtree:true, attributes:true, attributeFilter:['src','poster']})
    setInterval(scan, 2500)
    window.addEventListener('scroll', positionOverlay, {passive:true})
    window.addEventListener('resize', positionOverlay)
  }
  start()
})()
