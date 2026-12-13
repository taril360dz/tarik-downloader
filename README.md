# Tarik's Downloader

**Version 0.6.1 development preview**

Rust + Tauri desktop download manager for Windows and Linux, with a dark React UI and browser link capture for Chromium-based browsers and Firefox.

> **Development preview — not yet a production release.** The source includes the application changes described below, but native compilation and end-to-end network tests must be run on Windows and Linux before relying on it for important downloads.

## Implemented in this revision

- Manually add HTTP/HTTPS links from the desktop application's **Add URL** dialog.
- GET, POST, PUT, PATCH, DELETE and HEAD request methods; custom headers and request bodies are available in the add dialog. Non-GET methods use a single request and are not automatically retried because repeating non-idempotent requests can have side effects.
- Parallel HTTP byte-range downloads with a 1–32 connection setting and a single-stream fallback.
- Pause/resume and restart recovery for completed segments. ETag / Last-Modified validators are stored and checked before reusing segments; changed representations invalidate stale parts.
- SQLite WAL persistence, automatic queue recovery and a three-download concurrency limit.
- Automatic retry for failed range segments.
- Live byte progress and approximate aggregate transfer speed; configurable global bandwidth cap (0 means unlimited).
- SHA-256 is calculated after the download using a streaming file reader. An optional expected SHA-256 in the add dialog is compared before the item is marked completed.
- Native folder picker for choosing the destination directory.
- Desktop UI language selector: English, French and Arabic (RTL layout for Arabic).
- Browser popup localization in English, French and Arabic; detected video capture and link context menus for Chromium-based browsers and Firefox.

## Important behavior and limitations

- Range-based downloads can resume completed segments. Partial in-flight segment files are discarded when paused; that segment is restarted on resume.
- Servers without byte-range support use a single stream. The current single-stream fallback restarts from byte zero after pause/restart; it does not append to a partial response.
- ETag / Last-Modified validation protects the segmented resume path when the server supplies validators. Servers that provide neither validator cannot be proven to serve the same representation across restarts.
- The global limiter is process-wide and applies to bytes read by active download streams. Speed is approximate and can fluctuate.
- HTTP methods other than GET are sent as one request and are not segmented. HEAD typically returns no body and is mainly useful for metadata checks, not saving a file.
- FTP, BitTorrent/magnet, scheduled downloads, proxy configuration, per-host limits, download categories, and automatic browser cookie transfer are not implemented in this revision. HLS/DASH video capture is supported through an external FFmpeg installation; DRM-protected streams are not supported.
- Browser extension detects candidate video URLs in the active page and lists them in its popup; users choose which one to send. It also provides a right-click video context-menu action. It does not silently intercept every browser download.
- The extension inbox is polled by the desktop app. The desktop application must be running to receive links.
- Windows and Linux packages must be built on their respective platforms. No signed installer or universal portable bundle is produced by this source archive.

## Requirements

- Rust stable + Cargo.
- Node.js 20+ and npm.
- Tauri 2 platform prerequisites: WebView2 on Windows; WebKitGTK and the Tauri Linux build dependencies on Linux. See <https://tauri.app/start/prerequisites/>.

## Run in development

```bash
npm install
cd src-tauri
cargo check
cd ..
npm run tauri:dev
```

## Build installers

```bash
npm install
npm run tauri:build
```

Tauri places bundles under `src-tauri/target/release/bundle/`. Build Windows packages on Windows and Linux packages on Linux. The Windows build is not guaranteed to be a self-contained portable executable because WebView2 may be supplied by the OS/runtime installer.

## Browser extension

1. Build the native messaging executable:

   ```bash
   cd src-tauri
   cargo build --release --bin tarik-native-host
   ```

2. For Chromium, copy `extension/manifest.chromium.json` to `extension/manifest.json`. For Firefox, copy `extension/manifest.firefox.json` to `extension/manifest.json`.
3. Load the `extension/` directory as an unpacked extension in the browser.
4. Register the native messaging host with the provided platform script. Chromium requires its extension ID. Firefox uses the configured add-on ID `tariks-downloader@local`.
5. Restart the browser and desktop app.

The host registration scripts assume the native executable remains at the path recorded in the native host manifest. For a distributable installer, the installer should place the native host beside the desktop app and write the native host manifest using the final installed path.

## Data

SQLite database and extension inbox are stored in the Tauri application data directory. Download files are saved in the user-selected folder. Segmented downloads use a hidden `.tarik-<id>-parts` directory beside the destination file until assembly is complete.

## Verification status

The v0.2.5 baseline had not been compiled in the previous execution environment. See the v0.2.6 verification notes below for the latest build status and required platform checks.


## Version 0.2.4 updates

- GitHub and other release-asset downloads now allow up to 20 HTTP redirects.
- GET requests retry transient connection failures and retry through an HTTP/1.1-only client if the preferred HTTP connection fails.
- Removed the zero-duration total request timeout from the HTTP client; connection and stalled-read timeouts remain enabled.
- Range requests explicitly ask for identity encoding to avoid compressed transfer bodies interfering with byte ranges.
- Connection failures now include the request URL, retry path, and practical network troubleshooting hints.
- Refreshed interface typography and styling, with Midnight, Graphite, Ocean, Aurora, and Paper presets.
- Theme Studio lets you create and save custom palettes. Custom themes and the selected theme are stored locally in the WebView and restored on the next launch.

Google Fonts are optional: the interface falls back to installed system fonts when the network is unavailable.

### GitHub release URL troubleshooting

GitHub release URLs redirect to a release-assets host. The downloader follows redirects automatically (up to 20 hops) and retries failed GET connections using HTTP/1.1 if the preferred HTTP connection fails. If a download still fails, check that the GitHub release and asset are public and available, and that DNS, TLS inspection, firewall, VPN, or proxy settings permit connections to both `github.com` and GitHub's release asset CDN. The error now includes details from the failed attempts.

### Creating a theme

Open **Theme Studio** from the sidebar or the palette button. Set a name, choose the accent, secondary accent, background, surface, text color and font, then save. The new theme is added to the theme selector and persists locally between launches.


## High-speed transfers (v0.2.4)

- The default connection count is now 16 per download; you can raise it to 24 or 32 for servers that benefit from parallel HTTP range requests. The server must support byte ranges. More connections do not guarantee higher speed and can reduce performance on some hosts.
- Progress/database/event updates are batched, segment files use buffered I/O, and completed segments are assembled as a stream rather than loaded entirely into memory.
- A 1 Gbit/s link has a theoretical ceiling of 125 MB/s (usually lower after protocol overhead). The actual speed is also limited by the remote server/CDN, Wi-Fi, VPN, router, disk, and per-IP throttling. Test with multiple known-fast sources before diagnosing the application as the bottleneck.

## Browser video capture (v0.2.4)

The extension detects direct video URLs plus non-DRM HLS (.m3u8) and DASH (.mpd) manifests observed in page video elements, resource requests, fetch, and XHR. Open the extension popup to select a detected stream, use the small **Download video** button shown when hovering a detected video, or right-click a video and choose **Download video with Tarik's Downloader**. The page URL is forwarded as a Referer header where available. The capture is best-effort: sites that hide sources behind blob URLs, service workers, short-lived signatures, or browser-only authorization may not expose a reusable URL.

Direct MP4/WebM files use the built-in download engine. HLS/DASH manifests are handed to FFmpeg for stream-copy muxing; install FFmpeg and ensure `ffmpeg.exe` is on PATH before launching the desktop application. The app does not bundle FFmpeg. HLS/DASH pause currently stops FFmpeg and a resume starts that stream again from the beginning; it does not yet persist individual media segments. DRM-protected streams cannot be downloaded. Some sites require cookies or authorization headers that the extension cannot always transfer; those downloads may fail. Respect copyright and the site's terms. Some sites require cookies, authorization headers, or signed URLs that the extension cannot always transfer; those downloads may fail. Respect copyright and the site's terms.


## v0.2.5 additions

- **Proxy:** configure an HTTP, HTTPS or SOCKS5 proxy in the desktop app. It applies to newly created HTTP clients; restart active transfers after changing it.
- **Scheduled downloads:** choose a local date/time in the Add Download dialog. Scheduled jobs remain queued until their start time.
- **Automatic categories:** downloads are categorized by their final file extension (Archives, Media, Documents, Software, Images or Other).
- **Queue priorities:** assign priorities from -10 to +10 and adjust queued items with the up/down controls.
- **Browser cookies:** the extension can forward cookies applicable to the requested URL together with the Referer. Cookies are stored with the local download request headers in the app's SQLite database. Proxy URLs (including credentials) are also stored locally in settings. Only enable these features on a trusted local machine; do not share the database or logs.
- **Single-stream recovery:** partial bytes are retained. If a server accepts a later Range request, the app resumes from the partial length. If it does not support ranges, HTTP does not provide a safe way to continue from an arbitrary byte offset, so the retry restarts from zero.
- **About panel:** displays the application author contact details.

### Build browser extensions

Run `bash scripts/build-extensions.sh` (or `scripts\build-extensions.ps1` in PowerShell) from the project root. The generated packages are in `dist/`:

- `tarik-downloader-chromium-extension-v0.2.5.zip` — Chrome, Edge and other Chromium browsers.
- `tarik-downloader-firefox-extension-v0.2.5.zip` — Firefox.

Load the extracted folder as an unpacked extension (Chromium: `chrome://extensions` with Developer mode; Firefox: `about:debugging#/runtime/this-firefox` → Load Temporary Add-on and select `manifest.json`). The native messaging host must also be built and registered using the platform scripts.

### Platform validation

The GitHub Actions workflow builds and tests the Rust/native host and frontend on Windows and Linux. Local checks are useful, but the actual Windows/Linux GUI and browser integration still need to be exercised on those operating systems with the native host registered.

## v0.2.6 additions

- **Per-host connection control:** each host starts conservatively and its connection budget is adjusted using response status and response latency. A shared host gate caps concurrent segment requests across downloads to the same origin, reducing the chance of overwhelming one server.
- **Transfer health monitor:** stalled response reads time out after 45 seconds. Segmented transfers retry failed segments with exponential backoff; single-stream transfers preserve buffered progress and can be resumed when the server supports ranges. Errors are labeled as server, network, or disk bottlenecks when the available signals support that diagnosis. Disk warnings use slow write operations as a heuristic.
- **Bandwidth schedule:** set separate shared speed limits for working hours and nighttime. The schedule uses the computer's local time and supports windows that cross midnight. A zero limit means unlimited. Disabling the schedule restores the manually selected global limit.
- **System tray:** closing the main window hides the app in the notification area instead of terminating active downloads. Use the tray icon to reopen the window, or choose **Quit** to exit the application.
- **New app icon:** updated high-resolution PNG and multi-size Windows ICO assets are included.

### v0.2.6 verification notes

This source package was prepared from the v0.2.5 source. The current execution environment does not have Cargo, and npm dependency installation did not finish, so this revision has not been compiled here. Before treating it as a release, build on Windows with `npm install`, `npm run build`, and `npm run tauri:build`; then verify tray behavior, scheduling across a work/night boundary, multi-download same-host limits, HTTP 429/503 handling, stalled servers, and slow destination disks. Linux tray support depends on the desktop environment's system-tray implementation and should be tested on the target desktop.

## Browser extension v0.2.7

The Chromium and Firefox extensions now capture direct video URLs and discover HLS/DASH manifests through video elements, resource timing, and page-context `fetch`/XHR observation. HLS master playlists are inspected for variant qualities and alternate audio/subtitle renditions. The popup displays page title, poster thumbnail, dimensions, duration, detected format, HLS quality choices, and available track metadata. The extension forwards the selected URL, Referer, and cookies available to the browser cookie API through the existing `com.tarik.downloader` native-messaging host.

Build both extension packages:

- Windows: `powershell -ExecutionPolicy Bypass -File scripts/build-extensions.ps1`
- Linux/macOS: `bash scripts/build-extensions.sh`

Packages are written to `dist/tarik-downloader-chromium-extension-v0.2.7.zip` and `dist/tarik-downloader-firefox-extension-v0.2.7.zip`.

Limitations: DRM-protected streams are not decrypted or bypassed. Blob URLs are not themselves downloadable; the extension attempts to identify the underlying HTTP(S) manifest/segments. HLS variant selection is supported by choosing the child playlist. DASH quality and separate audio/subtitle rendition selection are currently displayed as detected metadata but the native FFmpeg job still uses FFmpeg's default stream selection. Subtitle renditions exposed only as HLS playlists are not converted to standalone subtitle files. Browser cookie access is subject to each browser's cookie permissions and the active session.

## Tarik's Downloader 0.3.0 (base release)

This release consolidates the 0.2.x work and fixes the Tauri 2.13 tray-icon compilation error. Tauri's `Image` API accepts raw RGBA pixel data; the bundled PNG is now decoded with the `image` crate and passed to `Image::new_owned` instead of calling the removed `Image::from_bytes` constructor.

### 0.3.0 changes

- Updated application, Cargo, Tauri, package and browser-extension versions to `0.3.0`.
- Fixed tray icon construction for Tauri 2.13 by decoding the embedded PNG into owned RGBA bytes and explicit dimensions.
- FFmpeg stream-copy jobs now explicitly map the first available video, audio and subtitle streams and preserve source metadata. Optional maps allow video-only and audio-only sources to proceed without missing-stream errors.
- Retained the 0.2.5–0.2.7 features: per-host connection adaptation, transfer health diagnostics, scheduled bandwidth limits, tray hide/restore, browser media detection, HLS variant selection, audio/subtitle metadata discovery, cookies/Referer forwarding, SHA-256 verification, categories and priorities.

### Build

```powershell
npm install
npm run build
npm run tauri:build
```

The tray icon fix requires the `image` PNG decoder dependency. If Cargo reports a dependency-resolution error, run `cargo update` from `src-tauri` and rebuild. For browser packages run `scripts\\build-extensions.ps1` on Windows or `bash scripts/build-extensions.sh` on Linux.

### Verification status

Source-level checks and archive integrity can be run independently, but a release build must still be compiled on the target Windows/Linux environments. Test FFmpeg against video-only, audio/video, and subtitle-containing HLS/DASH sources; not all subtitle codecs can be muxed into MP4 by stream copy. DRM-protected streams remain unsupported.


## v0.3.1 stream selection and library improvements

- The extension popup now offers HLS/DASH video variants and selectable audio/subtitle streams when the manifest exposes stream indices. Selected stream ordinals are forwarded over the existing native messaging protocol, persisted in SQLite, and applied through FFmpeg `-map` selectors.
- DASH manifest inspection now records representation IDs, resolution, bandwidth, language and media-type stream ordinals. HLS variant selection continues to use the selected child playlist.
- Added optional category-folder organization for new desktop downloads. When enabled, completed files are saved under a category subfolder of the selected destination. The category filter and category counts provide a more useful download library view.
- SHA-256 verification remains part of the completion pipeline, including optional expected-hash comparison.

Stream indices depend on how FFmpeg's demuxer exposes a particular manifest. Some DASH MPDs use complex adaptation/representation layouts, and subtitle codecs may not be compatible with MP4 stream-copy muxing. If a selected track cannot be mapped, retry with Default/Auto or use a compatible output container. DRM-protected streams remain unsupported.


## Tarik's Downloader 0.3.1

- Added selectable HLS/DASH video variants and selectable audio/subtitle stream ordinals in the browser popup. The chosen selections are passed through native messaging, persisted with the download, and translated into FFmpeg stream maps. For HLS, the master playlist is retained as the FFmpeg input so alternate audio/subtitle renditions remain available while selecting a video rendition.
- Added category count chips and category filtering in the download library.
- Added optional per-download category-folder organization, with categories derived from the final filename extension.
- Extended the SQLite schema through additive migrations; existing download databases are retained.
- Updated Chromium and Firefox extension packaging scripts and version metadata to 0.3.1.

### 0.3.1 verification limits

The extension JavaScript syntax, extension manifests, ZIP integrity, Cargo manifest TOML, Tauri/package JSON, and the SQLite insert statement were checked in the build workspace. The environment did not have Cargo or the installed npm dependencies, and npm installation timed out. Consequently, Rust compilation, TypeScript type-checking with React/Tauri dependencies, and end-to-end Windows/Linux FFmpeg track selection are not certified by this package. Validate selected audio/video/subtitle streams against representative HLS and DASH manifests before treating this as a production release.


## v0.3.2 changes

- Firefox Native Messaging now uses per-request JSON files and waits for the desktop app to create the download before replying. Requests are acknowledged with the created download record, errors are returned to Firefox, and request IDs are persisted to avoid duplicate downloads on retries.
- Windows builds bundle `tarik-native-host.exe`. NSIS installs and unregisters the Firefox native-host manifest; MSI registers it through the app's first-run setup and removes the registry key on uninstall.
- The app includes system diagnostics for the database, HTTP engine, FFmpeg, Firefox, Chrome and Edge native-host registration.
- Download rows include an action to open the containing folder (and select the file when available).
- URL-derived names now decode percent-encoded UTF-8 and check common filename query parameters; RFC 5987 `Content-Disposition` filenames are handled case-insensitively.

Build Windows installers with `scripts\build-windows.ps1`. The script builds the native host first and stages it in `src-tauri\resources` before bundling.


## v0.4.0 remote dashboard

The desktop process can host a responsive remote dashboard on TCP port `47821`.
Enable it from **Remote access** in the sidebar, then restart the desktop application.
The dashboard is served by the same Rust process as the download engine and uses a
long random bearer token. The token can be copied or regenerated in the desktop UI.

- Same network: open `http://<Windows-PC-LAN-IP>:47821/` from a phone on the same Wi-Fi.
- Tailscale: install Tailscale on the PC and phone, then open `http://<PC-Tailscale-IP>:47821/`.
- HTTPS: use Tailscale Serve or a TLS-terminating reverse proxy in front of the local
  service. Do not expose the raw HTTP port directly to the public internet.

The remote dashboard currently refreshes download state every 2.2 seconds. The
remote API is disabled by default and only starts after enabling it and restarting.
The API supports listing, adding, pausing, resuming, and removing downloads. The
remote add form writes to a destination path on the Windows PC, not the phone.


## v0.5.0 interface and browser integration

## v0.6.0 smart library and dependency management

- Expanded automatic file categories: Video, Audio, Archives, Documents, Software, Images, Code and Other.
- Custom extension-to-category rules persisted in SQLite; manual category reassignment from download details. Completed files organized by category are moved when their category is changed.
- Duplicate active URL detection prevents accidentally queuing the same URL twice.
- New Libraries page detects FFmpeg on PATH and offers winget installation for current-user or machine scope.
- New download details dialog, persistent completion notification center, category rules page and consistent spacing refinements.
- Browser native host and extension package version bumped to 0.6.1; extension-originated downloads default to category folder organization.

Dependency installation uses Windows Package Manager. Current-user scope is per-user package installation, not a private bundled copy inside the application directory.

- Refreshed desktop visual system with responsive sidebar navigation, denser download rows, clearer progress and adaptive small-window layouts.
- Added dedicated Media Capture and Browser Integration workspaces.
- Added a native messaging ping/acknowledgement handshake so the extension can distinguish a registered native host from a running desktop app.
- The extension popup now displays live desktop connectivity and refreshes connection state alongside detected media.
- Browser diagnostics remain available in the desktop application.

Build on Windows with `npm install`, `npm run build`, then `npm run tauri:build`. Build the browser bundles with `npm run build:extensions:windows`.


## v0.6.1 language, startup and remote dashboard

- English, French and Arabic language selection is remembered between launches; first launch follows the operating-system language when supported. Arabic enables right-to-left layout.
- Windows startup can be enabled per user from Settings. The app starts hidden in the system tray; the installer preserves the preference across upgrades and removes the Run entry on uninstall.
- Remote dashboard adds summary metrics, search, status/category filters, per-download priority, retry, source/destination details and an improved mobile layout.
- Remote API status includes aggregate download counts and throughput metrics.

Remote access still uses HTTP on the local network. Use a VPN or HTTPS reverse proxy for remote access; do not expose the port directly to the public internet. The enable switch and regenerated token still require an app restart.


## v0.6.2 remembered download location

- The application remembers the last destination folder used for a successfully added download.
- The destination is stored in the existing SQLite settings table and restored when the application starts.
- On a fresh installation, or when no saved destination exists, the app uses the operating system Downloads folder (Tauri's Downloads directory with a platform fallback).
- Downloads submitted by the browser extension use the same remembered location.
