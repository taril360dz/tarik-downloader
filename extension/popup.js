const api = typeof browser !== 'undefined' ? browser : chrome
const input = document.getElementById('url')
const status = document.getElementById('status')
const button = document.getElementById('send')
const mediaList = document.getElementById('media-list')
const count = document.getElementById('count')
const connection = document.getElementById('connection')
let activeTabUrl = ''
let activeTabId = null
const translations = {
  en:{subtitle:'Advanced media capture',detected:'Detected media',manual:'Direct download URL',placeholder:'https://example.com/file.zip',initial:'Start the desktop app and register the native host.',send:'Add to download queue',sending:'Sending…',ok:'Sent to Tarik’s Downloader.',invalid:'Enter a valid HTTP or HTTPS URL.',failed:'Could not reach the desktop app.',empty:'No downloadable media detected yet. Start playing the video and refresh.',download:'Download',quality:'Quality',audio:'Audio',subtitles:'Subtitles',hls:'HLS stream',dash:'DASH stream',video:'Video file',note:'HLS/DASH streams require FFmpeg. DRM-protected streams cannot be decrypted.',checking:'Checking app…',offline:'App offline',hostUnavailable:'Native host unavailable',desktopApp:'Desktop app',default:'Default',auto:'Auto',variant:'Variant',refresh:'Refresh detection'},
  fr:{subtitle:'Capture multimédia avancée',detected:'Médias détectés',manual:'Lien de téléchargement direct',placeholder:'https://example.com/fichier.zip',initial:'Lancez l’application et enregistrez l’hôte natif.',send:'Ajouter à la file',sending:'Envoi…',ok:'Envoyé à Tarik’s Downloader.',invalid:'Saisissez une URL HTTP ou HTTPS valide.',failed:'Impossible de joindre l’application.',empty:'Aucun média détecté. Lancez la vidéo puis actualisez.',download:'Télécharger',quality:'Qualité',audio:'Audio',subtitles:'Sous-titres',hls:'Flux HLS',dash:'Flux DASH',video:'Fichier vidéo',note:'Les flux HLS/DASH nécessitent FFmpeg. Les flux protégés par DRM ne peuvent pas être déchiffrés.',checking:'Vérification…',offline:'Application hors ligne',hostUnavailable:'Hôte natif indisponible',desktopApp:'Application de bureau',default:'Par défaut',auto:'Automatique',variant:'Variante',refresh:'Actualiser la détection'},
  ar:{subtitle:'التقاط وسائط متقدم',detected:'الوسائط المكتشفة',manual:'رابط تنزيل مباشر',placeholder:'https://example.com/file.zip',initial:'شغّل التطبيق وسجّل مضيف الرسائل أولاً.',send:'إضافة إلى قائمة التنزيل',sending:'جارٍ الإرسال…',ok:'تم الإرسال إلى Tarik’s Downloader.',invalid:'أدخل رابط HTTP أو HTTPS صالحًا.',failed:'تعذر الاتصال بالتطبيق.',empty:'لم يتم اكتشاف وسائط. شغّل الفيديو ثم حدّث القائمة.',download:'تنزيل',quality:'الجودة',audio:'الصوت',subtitles:'الترجمة',hls:'بث HLS',dash:'بث DASH',video:'ملف فيديو',note:'تتطلب تدفقات HLS/DASH تثبيت FFmpeg. لا يمكن فك تشفير التدفقات المحمية.',checking:'جارٍ التحقق…',offline:'التطبيق غير متصل',hostUnavailable:'المضيف الأصلي غير متاح',desktopApp:'تطبيق سطح المكتب',default:'افتراضي',auto:'تلقائي',variant:'نسخة',refresh:'تحديث الاكتشاف'}
}
let lang = (navigator.language || 'en').toLowerCase().startsWith('ar') ? 'ar' : (navigator.language || 'en').toLowerCase().startsWith('fr') ? 'fr' : 'en'
let text = translations[lang]
function applyLanguage(next = lang) {
  lang = translations[next] ? next : 'en'
  text = translations[lang]
  document.documentElement.lang = lang
  document.documentElement.dir = lang === 'ar' ? 'rtl' : 'ltr'
  button.textContent = text.send
  document.querySelector('header small').textContent = text.subtitle
  document.querySelector('.section-title').textContent = text.detected
  document.querySelector('label[for=url]').textContent = text.manual
  input.placeholder = text.placeholder
  status.textContent = text.initial
  document.querySelector('.note').textContent = text.note
  const refresh = document.getElementById('refresh')
  refresh.title = text.refresh
  refresh.setAttribute('aria-label', text.refresh)
}
applyLanguage()
async function updateConnection() {
  connection.className = 'connection checking'
  connection.querySelector('span').textContent = text.checking
  try {
    const result = await api.runtime.sendMessage({type:'desktop-status'})
    if (result?.language && translations[result.language]) applyLanguage(result.language)
    connection.className = `connection ${result?.ok ? 'connected' : 'disconnected'}`
    connection.querySelector('span').textContent = result?.ok ? `${result.app || text.desktopApp} · ${result.version || ''}` : text.offline
    status.textContent = result?.ok ? (lang === 'fr' ? 'Connecté à l’application de bureau.' : lang === 'ar' ? 'متصل بتطبيق سطح المكتب.' : 'Connected to the desktop application.') : text.initial
    status.className = result?.ok ? 'ok' : 'error'
  } catch { connection.className = 'connection disconnected'; connection.querySelector('span').textContent = text.hostUnavailable }
}
updateConnection()

const safeFilename = (title, ext) => `${(title || 'video').replace(/[<>:"/\\|?*\x00-\x1f]/g, '_').trim().slice(0,100) || 'video'}.${ext}`
const mediaExtension = item => {
  try { const path = new URL(item.url).pathname; const match = path.match(/\.([a-z0-9]{2,5})$/i); if (match && !['m3u8','mpd'].includes(match[1].toLowerCase())) return match[1].toLowerCase() } catch {}
  const mime = (item.mime || '').toLowerCase();
  if (mime.includes('webm')) return 'webm'; if (mime.includes('quicktime')) return 'mov'; if (mime.includes('audio/')) return mime.split('/')[1].split(';')[0] || 'm4a';
  return 'mp4'
}
function send(url, filename, media_type, referer, streams = {}) {
  return api.runtime.sendMessage({type:'download-captured-media',url,filename,media_type,referer,...streams}).then(result => {
    if (!result?.ok) throw new Error(result?.error || text.failed)
    return result
  })
}
function addButton(container, label, onClick, secondary = true) {
  const action = document.createElement('button')
  action.className = secondary ? 'secondary' : ''
  action.textContent = label
  action.addEventListener('click', onClick)
  container.append(action)
  return action
}
function render(items) {
  mediaList.replaceChildren()
  count.textContent = String(items.length)
  if (!items.length) { const p=document.createElement('p'); p.className='muted'; p.textContent=text.empty; mediaList.append(p); return }
  items.forEach(item => {
    const row=document.createElement('article'); row.className='media-item'
    const thumb=document.createElement('img'); thumb.className='thumb'; thumb.alt=''; thumb.src=item.poster || ''; thumb.onerror=()=>{thumb.style.visibility='hidden'}
    const info=document.createElement('div'); info.className='media-info'
    const title=document.createElement('b'); title.textContent=item.title || item.filename || text[item.media_type] || text.video; title.title=title.textContent
    const tags=document.createElement('div')
    const tag=document.createElement('span'); tag.className='tag'; tag.textContent=text[item.media_type] || text.video; tags.append(tag)
    if (item.height) { const q=document.createElement('span'); q.className='tag'; q.textContent=`${item.height}p`; tags.append(q) }
    if (item.duration) { const d=document.createElement('span'); d.className='tag'; d.textContent=`${Math.floor(item.duration/60)}:${String(Math.floor(item.duration%60)).padStart(2,'0')}`; tags.append(d) }
    const meta=document.createElement('small'); meta.className='meta'; meta.textContent=item.mime || new URL(item.url).hostname
    const url=document.createElement('small'); url.className='meta'; url.textContent=item.url; url.title=item.url
    info.append(title,tags,meta,url)
    const actions=document.createElement('div'); actions.className='actions'
    let selectedUrl=item.url, selectedType=item.media_type
    const selectedStreams={video_stream:null,audio_stream:null,subtitle_stream:null}
    const variants=(item.variants || []).filter(v=>v.url && ['hls','dash'].includes(v.media_type))
    if (variants.length) {
      const select=document.createElement('select'); select.setAttribute('aria-label',text.quality)
      const base=document.createElement('option'); base.value=''; base.textContent=`${text.quality}: ${text.auto}`; select.append(base)
      variants.sort((a,b)=>(b.height||0)-(a.height||0)).forEach((variant,index)=>{
        const option=document.createElement('option'); option.value=String(index)
        option.textContent=variant.label || (variant.height ? `${variant.height}p` : text.variant)
        option.dataset.url=variant.url; option.dataset.type=variant.media_type
        option.dataset.stream=variant.stream_index ?? ''
        select.append(option)
      })
      select.addEventListener('change',()=>{
        const option=select.selectedOptions[0]
        if (!option.value) { selectedUrl=item.url; selectedType=item.media_type; selectedStreams.video_stream=null; return }
        selectedUrl=option.dataset.url || item.url; selectedType=option.dataset.type || item.media_type
        selectedStreams.video_stream=option.dataset.stream!=='' ? Number(option.dataset.stream) : null
      })
      actions.append(select)
    }
    const trackOptions=(item.tracks || []).filter(t=>Number.isInteger(t.stream_index))
    const audioOptions=trackOptions.filter(t=>/audio/i.test(t.type))
    const subtitleOptions=trackOptions.filter(t=>/subtitle|text/i.test(t.type))
    const addTrackSelect=(options,label,key)=>{
      if (!options.length) return
      const select=document.createElement('select'); select.setAttribute('aria-label',label)
      const automatic=document.createElement('option'); automatic.value=''; automatic.textContent=`${label}: ${text.default}`; select.append(automatic)
      options.forEach(track=>{const option=document.createElement('option');option.value=String(track.stream_index);option.textContent=track.name || track.language || `${label} ${track.stream_index+1}`;select.append(option)})
      select.addEventListener('change',()=>{selectedStreams[key]=select.value===''?null:Number(select.value)})
      actions.append(select)
    }
    addTrackSelect(audioOptions,text.audio,'audio_stream')
    addTrackSelect(subtitleOptions,text.subtitles,'subtitle_stream')
    const download=addButton(actions,text.download,async()=>{
      download.disabled=true;download.textContent='…'
      try { await send(selectedUrl,safeFilename(item.title || 'video',mediaExtension(item)),selectedType,item.referer,selectedStreams); download.textContent='✓';download.classList.add('done') }
      catch(error){download.disabled=false;download.textContent=text.download;status.textContent=error.message;status.className='error'}
    },false)
    row.append(thumb,info)
    info.append(actions)
    if ((item.tracks || []).length || (item.subtitles || []).length || (item.audio_tracks || []).length) {
      const trackRow=document.createElement('div'); trackRow.className='track-row'
      ;[...(item.tracks || []),...(item.subtitles || []).map(t=>({...t,type:'SUBTITLES'})),...(item.audio_tracks || []).map(t=>({...t,type:'AUDIO'}))].forEach(track=>{
        const isSubtitle=/text|subtitle/i.test(track.type || track.kind || '')
        const label=`${isSubtitle ? text.subtitles : text.audio}: ${track.language || track.name || track.label || 'Default'}`
        const badge=document.createElement('span'); badge.className='tag'; badge.textContent=label; trackRow.append(badge)
      })
      info.append(trackRow)
    }
    mediaList.append(row)
  })
}
async function refresh() {
  if (activeTabId == null) return render([])
  try { const result=await api.runtime.sendMessage({type:'get-captured-media',tabId:activeTabId});render(result?.items || []) }
  catch { render([]) }
}
api.tabs.query({active:true,currentWindow:true}).then(tabs => {
  const tab=tabs[0]
  if (tab?.url?.startsWith('http')) { input.value=tab.url; activeTabUrl=tab.url }
  activeTabId=tab?.id ?? null
  refresh()
}).catch(() => render([]))
document.getElementById('refresh').addEventListener('click',()=>{refresh();updateConnection()})
button.addEventListener('click', async () => {
  const url=input.value.trim()
  if (!/^https?:\/\//i.test(url)) { status.textContent=text.invalid; status.className='error'; return }
  button.disabled=true;button.textContent=text.sending
  try { await send(url,null,null,activeTabUrl);status.textContent=text.ok;status.className='ok' }
  catch(error){status.textContent=error.message || text.failed;status.className='error'}
  finally{button.disabled=false;button.textContent=text.send}
})
