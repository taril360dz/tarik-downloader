(() => {
  if (window.__tarikVideoHookInstalled) return
  window.__tarikVideoHookInstalled = true

  const emit = (url, mime = '', extra = {}) => {
    try {
      const parsed = new URL(url, location.href)
      if (!['http:', 'https:'].includes(parsed.protocol)) return
      const path = parsed.pathname.toLowerCase()
      const type = String(mime).toLowerCase()
      let mediaType = null
      if (/\.m3u8$/i.test(path) || type.includes('mpegurl')) mediaType = 'hls'
      else if (/\.mpd$/i.test(path) || type.includes('dash+xml')) mediaType = 'dash'
      else if (/\.(mp4|m4v|webm|mov|mkv|avi|ogv)$/i.test(path) || /^video\/(mp4|webm|quicktime|x-matroska)/.test(type)) {
        if (!/(segment|chunk|frag|\.m4s|\.ts)(\b|$)/i.test(path)) mediaType = 'video'
      }
      if (mediaType) window.postMessage({source:'tarik-video-hook', url:parsed.href, mime:type, media_type:mediaType, ...extra}, '*')
    } catch {}
  }

  const parseHls = (url, text) => {
    const lines = text.split(/\r?\n/).map(line => line.trim()).filter(Boolean)
    const variants = []
    let pending = null, videoIndex = 0
    for (const line of lines) {
      if (line.startsWith('#EXT-X-STREAM-INF:')) {
        const attrs = Object.fromEntries([...line.matchAll(/([A-Z0-9-]+)=((?:"[^"]*")|[^,]*)/g)].map(m => [m[1], m[2].replace(/^"|"$/g, '')]))
        pending = {bandwidth:Number(attrs.BANDWIDTH || 0), resolution:attrs.RESOLUTION || '', codecs:attrs.CODECS || '', label:attrs.RESOLUTION || (attrs.BANDWIDTH ? `${Math.round(Number(attrs.BANDWIDTH)/1000)} kbps` : 'Auto')}
      } else if (pending && !line.startsWith('#')) {
        variants.push({...pending, url:new URL(line, url).href, media_type:'hls', stream_index:videoIndex++})
        pending = null
      }
    }
    let audioIndex = 0, subtitleIndex = 0
    const tracks = lines.filter(line => line.startsWith('#EXT-X-MEDIA:')).map(line => {
      const attrs = Object.fromEntries([...line.matchAll(/([A-Z0-9-]+)=((?:"[^"]*")|[^,]*)/g)].map(m => [m[1], m[2].replace(/^"|"$/g, '')]))
      const type = attrs.TYPE || ''
      const stream_index = type === 'AUDIO' ? audioIndex++ : type === 'SUBTITLES' ? subtitleIndex++ : -1
      return {type, language:attrs.LANGUAGE || '', name:attrs.NAME || '', url:attrs.URI ? new URL(attrs.URI, url).href : url, default:attrs.DEFAULT === 'YES', stream_index}
    })
    return {variants, tracks}
  }

  const parseDash = (url, text) => {
    const variants = []
    const tracks = []
    let videoIndex = 0, audioIndex = 0, subtitleIndex = 0
    const adaptation = [...text.matchAll(/<AdaptationSet\b([^>]*)>([\s\S]*?)<\/AdaptationSet>/gi)]
    for (const match of adaptation) {
      const attrs = match[1], body = match[2]
      const mime = (attrs.match(/mimeType=["']([^"']+)/i) || [])[1] || ''
      const contentType = (attrs.match(/contentType=["']([^"']+)/i) || [])[1] || ''
      const lang = (attrs.match(/lang=["']([^"']+)/i) || [])[1] || ''
      const isVideo = /video/i.test(mime) || contentType === 'video'
      const isAudio = /audio/i.test(mime) || contentType === 'audio'
      const isText = /text|subtitle|application\/ttml|vtt/i.test(mime) || contentType === 'text'
      const streamIndex = isVideo ? videoIndex : isAudio ? audioIndex++ : isText ? subtitleIndex++ : -1
      const reps = [...body.matchAll(/<Representation\b([^>]*)\/?>(?:([\s\S]*?)<\/Representation>)?/gi)]
      for (const rep of reps) {
        const a = rep[1]
        const get = key => (a.match(new RegExp(`${key}=["']([^"']+)`, 'i')) || [])[1] || ''
        const width = Number(get('width') || (attrs.match(/width=["']([^"']+)/i) || [])[1] || 0)
        const height = Number(get('height') || (attrs.match(/height=["']([^"']+)/i) || [])[1] || 0)
        const bandwidth = Number(get('bandwidth') || 0)
        const repId = get('id')
        if (isVideo || width || height) variants.push({url, media_type:'dash', width, height, resolution:height ? `${height}p` : '', bandwidth, codecs:get('codecs'), label:height ? `${height}p${bandwidth ? ` · ${Math.round(bandwidth/1000)} kbps` : ''}` : (repId || 'Video'), stream_index:videoIndex++, representation_id:repId})
      }
      if (isAudio || isText) {
        const label = (attrs.match(/label=["']([^"']+)/i) || [])[1] || lang || mime || 'Track'
        tracks.push({type:isText ? 'SUBTITLES' : 'AUDIO', language:lang, name:label, url, default:/audio/i.test(mime) && /default/i.test(attrs), stream_index:Math.max(streamIndex,0)})
      }
    }
    return {variants, tracks}
  }

  const inspectManifest = async (url, mime) => {
    try {
      const response = await originalFetch(url, {credentials:'include'})
      if (!response.ok) return
      const text = await response.clone().text()
      const result = mime.includes('mpegurl') || /\.m3u8(?:$|\?)/i.test(url) ? parseHls(url, text) : parseDash(url, text)
      window.postMessage({source:'tarik-video-manifest', url, media_type:mime.includes('mpegurl') || /\.m3u8(?:$|\?)/i.test(url) ? 'hls' : 'dash', ...result}, '*')
    } catch {}
  }

  const originalFetch = window.fetch
  window.fetch = async function(...args) {
    const response = await originalFetch.apply(this, args)
    const requestUrl = typeof args[0] === 'string' ? args[0] : args[0]?.url
    if (requestUrl) {
      const mime = response.headers.get('content-type') || ''
      emit(response.url || requestUrl, mime)
      if (/mpegurl|dash\+xml/i.test(mime) || /\.(m3u8|mpd)(?:$|\?)/i.test(requestUrl)) inspectManifest(response.url || requestUrl, mime)
    }
    return response
  }
  const originalOpen = XMLHttpRequest.prototype.open
  const originalSend = XMLHttpRequest.prototype.send
  XMLHttpRequest.prototype.open = function(method, url, ...rest) { this.__tarikUrl = url; return originalOpen.call(this, method, url, ...rest) }
  XMLHttpRequest.prototype.send = function(...args) {
    this.addEventListener('load', () => {
      const url = this.responseURL || this.__tarikUrl
      const mime = this.getResponseHeader('content-type') || ''
      emit(url, mime)
      if (/mpegurl|dash\+xml/i.test(mime) || /\.(m3u8|mpd)(?:$|\?)/i.test(String(url))) inspectManifest(url, mime)
    }, {once:true})
    return originalSend.apply(this, args)
  }
})()
