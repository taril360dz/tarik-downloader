const api = typeof browser !== 'undefined' ? browser : chrome
const HOST = 'com.tarik.downloader'
const capturedKey = tabId => `tarik-captured-media-${tabId}`
const requestId = () => `${Date.now()}-${Math.random().toString(16).slice(2)}`
function titleFilename(title, url, mediaType) {
  if (!title || !['video','hls','dash'].includes(mediaType)) return null
  let clean = title.replace(/\s*[-|–]\s*(YouTube|Vimeo|Dailymotion).*$/i, '').replace(/[<>:\"/\\|?*\x00-\x1f]/g, '_').trim().replace(/[. ]+$/g, '')
  if (!clean) return null
  let extension = ''
  try {
    const path = new URL(url).pathname
    const match = path.match(/\.([a-z0-9]{2,5})$/i)
    extension = match ? `.${match[1].toLowerCase()}` : ''
  } catch {}
  if (['.m3u8','.mpd'].includes(extension) || !extension) extension = '.mp4'
  if (!/\.[a-z0-9]{2,5}$/i.test(clean)) clean += extension
  const suffix = clean.match(/\.[a-z0-9]{2,5}$/i)?.[0] || ''
  return suffix ? `${clean.slice(0, 180 - suffix.length)}${suffix}` : clean.slice(0, 180)
}

function classify(url, hintedType) {
  if (['hls','dash','video'].includes(hintedType)) return hintedType
  try {
    const path = new URL(url).pathname.toLowerCase()
    if (path.endsWith('.m3u8')) return 'hls'
    if (path.endsWith('.mpd')) return 'dash'
    if (/\.(mp4|m4v|webm|mov|mkv|avi|ogv)$/.test(path)) return 'video'
  } catch {}
  return 'video'
}

async function cookieHeader(url) {
  try {
    const matches = await api.cookies.getAll({url})
    return matches.map(item => `${item.name}=${item.value}`).join('; ')
  } catch (error) {
    console.debug('Cookie transfer unavailable for this URL', error)
    return ''
  }
}

async function sendToDesktop(url, filename, options = {}) {
  if (!/^https?:/i.test(url || '')) throw new Error('Only HTTP and HTTPS URLs can be sent to the desktop app')
  const cookie = await cookieHeader(url)
  return new Promise((resolve, reject) => {
    let port
    try {
      port = api.runtime.connectNative(HOST)
      let settled = false
      let finish = (error, value) => { if (settled) return; settled = true; error ? reject(error) : resolve(value) }
      port.onMessage.addListener(message => {
        if (message?.ok) finish(null, message)
        else finish(new Error(message?.error || 'Desktop app did not accept the URL'))
        try { port.disconnect() } catch {}
      })
      const timeout = setTimeout(() => { try { port.disconnect() } catch {} finish(new Error('Timed out waiting for the desktop app to add the download')) }, 25000)
      const complete = finish
      finish = (error, value) => { clearTimeout(timeout); complete(error, value) }
      port.onDisconnect.addListener(() => {
        const err = api.runtime.lastError
        if (err) finish(new Error(err.message))
        else if (!settled) finish(new Error('Native host disconnected before confirming the download'))
      })
      port.postMessage({
        type:'add_download', request_id:requestId(), url, filename:filename || (options.media_type ? titleFilename(options.title, url, options.media_type) : null) || null, source:'browser-extension',
        referer:options.referer || '', media_type:options.media_type || classify(url), cookie,
        video_stream:options.video_stream ?? null, audio_stream:options.audio_stream ?? null, subtitle_stream:options.subtitle_stream ?? null
      })
    } catch (error) { reject(error) }
  })
}


async function checkDesktopConnection() {
  return new Promise((resolve) => {
    let port
    let settled = false
    const finish = value => { if (settled) return; settled = true; clearTimeout(timeout); try { port?.disconnect() } catch {} resolve(value) }
    const timeout = setTimeout(() => finish({ok:false,error:'Desktop app did not respond. Start Tarik’s Downloader.'}), 4500)
    try {
      port = api.runtime.connectNative(HOST)
      port.onMessage.addListener(message => finish(message?.ok ? message : {ok:false,error:message?.error || 'Desktop app did not acknowledge the connection test.'}))
      port.onDisconnect.addListener(() => {
        const error = api.runtime.lastError
        if (!settled) finish({ok:false,error:error?.message || 'Native host disconnected before the desktop app responded.'})
      })
      port.postMessage({type:'ping',request_id:requestId()})
    } catch (error) { finish({ok:false,error:error?.message || String(error)}) }
  })
}

async function saveMedia(tabId, message) {
  if (tabId == null) return
  const key = capturedKey(tabId)
  const stored = await api.storage.local.get(key)
  const list = stored[key] || []
  const item = {
    url:message.url,
    media_type:classify(message.url, message.media_type),
    filename:message.filename || null,
    title:message.title || '',
    poster:message.poster || '',
    width:message.width || 0,
    height:message.height || 0,
    duration:message.duration || 0,
    mime:message.mime || '',
    referer:message.referer || '',
    variants:Array.isArray(message.variants) ? message.variants.slice(0, 30) : [],
    tracks:Array.isArray(message.tracks) ? message.tracks.slice(0, 30) : [],
    subtitles:Array.isArray(message.subtitles) ? message.subtitles.slice(0, 20) : [],
    audio_tracks:Array.isArray(message.audio_tracks) ? message.audio_tracks.slice(0, 20) : [],
    video_streams:Array.isArray(message.video_streams) ? message.video_streams.slice(0, 30) : [],
    last_seen:Date.now()
  }
  const existing = list.findIndex(entry => entry.url === item.url)
  if (existing >= 0) list[existing] = {...list[existing], ...item}
  else list.unshift(item)
  await api.storage.local.set({[key]:list.slice(0, 40)})
}

api.runtime.onInstalled.addListener(() => {
  api.contextMenus.create({id:'tarik-download-link', title:"Download link with Tarik's Downloader", contexts:['link']})
  api.contextMenus.create({id:'tarik-download-page', title:"Send page URL to Tarik's Downloader", contexts:['page']})
  api.contextMenus.create({id:'tarik-download-video', title:"Download video with Tarik's Downloader", contexts:['video']})
})

api.contextMenus.onClicked.addListener((info, tab) => {
  if (info.menuItemId === 'tarik-download-video' && info.srcUrl) {
    sendToDesktop(info.srcUrl, null, {referer:tab?.url || '', media_type:classify(info.srcUrl), title:tab?.title || ''}).catch(console.error)
    return
  }
  const url = info.linkUrl || (info.menuItemId === 'tarik-download-page' ? tab?.url : null)
  if (url && /^https?:/i.test(url)) sendToDesktop(url, null, {referer:tab?.url || ''}).catch(console.error)
})

api.runtime.onMessage.addListener((message, sender, sendResponse) => {
  if (message?.type === 'desktop-status') { checkDesktopConnection().then(sendResponse); return true }
  if (message?.type === 'desktop-ping') { checkDesktopConnection().then(sendResponse); return true }
  if (message?.type === 'media-detected' && /^https?:/i.test(message.url || '')) {
    saveMedia(sender.tab?.id, message).then(() => sendResponse({ok:true})).catch(error => sendResponse({ok:false,error:error.message}))
    return true
  }
  if (message?.type === 'get-captured-media') {
    const key = capturedKey(message.tabId)
    api.storage.local.get(key).then(stored => sendResponse({items:stored[key] || []})).catch(() => sendResponse({items:[]}))
    return true
  }
  if (message?.type === 'download-captured-media' && /^https?:/i.test(message.url || '')) {
    sendToDesktop(message.url, message.filename, {referer:message.referer, media_type:message.media_type, video_stream:message.video_stream, audio_stream:message.audio_stream, subtitle_stream:message.subtitle_stream, title:message.title}).then(sendResponse).catch(error => sendResponse({ok:false,error:error.message}))
    return true
  }
  if (message?.type === 'send-url' && /^https?:/i.test(message.url || '')) {
    sendToDesktop(message.url, message.filename, {referer:message.referer || sender.tab?.url || '', media_type:message.media_type}).then(sendResponse).catch(error => sendResponse({ok:false,error:error.message}))
    return true
  }
})

api.tabs.onRemoved?.addListener(tabId => { api.storage.local.remove(capturedKey(tabId)).catch(() => {}) })
