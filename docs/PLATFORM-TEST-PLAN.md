# Windows and Linux integration test plan

Run this plan against the packaged app and the native host on each target OS. The CI workflow currently verifies Rust compilation/tests, frontend type-check/build, native-host compilation, and Tauri packaging; browser/native-messaging behavior still requires a real browser session.

## Windows 10/11
- [ ] Install the MSI and NSIS packages; launch and close the app normally.
- [ ] Add a direct HTTP download and verify destination, filename, checksum, pause and resume.
- [ ] Verify segmented Range download and single-stream server behavior (Range ignored).
- [ ] Configure an authenticated HTTP proxy and a SOCKS5 proxy; verify a transfer through each.
- [ ] Schedule a download in the future; verify it stays queued and starts after the selected time.
- [ ] Change queue priorities while several downloads are queued; verify higher priority starts first.
- [ ] Verify automatic categories for archives, media, documents, software and images.
- [ ] Load the Chromium extension unpacked, register the native host, and send a normal link.
- [ ] Send an authenticated page resource and verify the matching URL cookies and Referer reach the server.
- [ ] Detect a direct video and an HLS/DASH manifest; verify FFmpeg integration where installed.

## Linux
- [ ] Install the DEB package or run the AppImage; launch and close the app normally.
- [ ] Repeat direct download, checksum, pause/resume, range and single-stream tests.
- [ ] Repeat HTTP/SOCKS5 proxy, scheduled start, priority and category tests.
- [ ] Load the Chromium extension and Firefox extension; register the native host for each browser.
- [ ] Verify cookie/Referer transfer and media detection.
- [ ] Verify file permissions and download destinations in the user's Downloads directory.

## Security and regression
- [ ] Confirm cookie-bearing database files are not shared; remove test credentials after validation.
- [ ] Confirm unsupported DRM streams are not presented as downloadable.
- [ ] Verify app restart restores queued/scheduled downloads and does not duplicate active jobs.


## v0.3.1 stream selection and organization
- [ ] On an HLS master playlist with at least two video variants, select each quality and verify FFmpeg maps the requested video stream.
- [ ] On HLS with alternate audio and subtitle renditions, select each available language and verify the output tracks with ffprobe.
- [ ] On DASH with multiple video representations and audio/subtitle adaptation sets, test each selector; if a stream cannot be mapped, confirm Auto/Default still works.
- [ ] Verify direct MP4/WebM downloads are unaffected by stream-selection fields.
- [ ] Enable category-folder organization and verify each file is written under the expected category subfolder; disable it and verify the selected destination is used directly.
- [ ] Filter the library by each category and confirm category counts match the displayed downloads.
- [ ] Verify expected SHA-256 match and mismatch outcomes.
