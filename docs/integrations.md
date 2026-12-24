# Nexus integration rollout

This branch is isolated from the publishing branch so an active release build is not cancelled. No upstream applications, independent updaters or additional always-running processes are to be installed.

## Batch 1: Fend

Use the dependency-free MIT fend-core 1.5.9 (pinned, upstream license retained) for shared advanced calculation previews in island Search, HyperSearch and Assistant. Prefix with '=' for explicit calculator mode; familiar arithmetic still uses the existing parsers as fallback. Automatic detection is limited to recognizable functions, conversions and numeric powers. The context is ephemeral, RNG disabled, no exchange-rate handler, and the evaluation has cooperative interruption and input/output bounds. No inference call for recognized calculations.

Before merging: resolve both Cargo graphs, review generated lockfiles, run the nexus-calc tests and existing Search/Assistant tests, and measure latency for malformed and large inputs. A cooperative deadline is not a hard execution limit; move preview computation off the UI thread if profiling shows a stall. Preserve date, decimal-comma, ordinary search and existing Assistant behavior. Test direct and voice command routing, units, invalid input and exact large values. The existing workspace lockfile may be stale independently of these changes; regenerate it with Cargo rather than inventing unrelated resolved dependencies.

## Batch 2: EcoPaste-inspired clipboard (initial implementation)

Implemented within the existing Rust clipboard: whole-history text/link/file deduplication for matching public entries from the same source, preserving the original ID and pin; word search, app: and is:pinned qualifiers, optional pinned filter icon, and no full payload clones during rendering. Marked private non-text copies are skipped because only text is protected by the current DPAPI path. Legacy private images/files are masked and excluded from search and drag-out; this does not retroactively encrypt or remove existing disk data. Count-cap reductions now delete returned image files and mark the store dirty. No Go dependency or new background process.

Remaining: user-defined groups, favorites distinct from pins, expiry settings, rich text/plain-text paste, image hashing, OCR and broader sensitive-content detection. Before merge test migrations, pin stability, separate provenance, private captures, image cleanup, UI layout at narrow widths and existing clipboard operations on Windows.

## Batch 3: AI Usage Bar-inspired monitoring (Groq first)

Use the existing response headers only. Capture valid RPD and TPM limit/remaining/reset snapshots before the streamed response body, including HTTP 429; forward only numeric quota metadata over existing worker IPC. Native Assistant usage details display the most recent response, sample age, remaining bars and expired-window status. No inferred daily token limit, no fake refresh requests, no additional network calls, no credential reuse, no persisted account data. Clear on reconnect/disconnect and preserve during local actions. Source: https://console.groq.com/docs/rate-limits.

Codex and Claude Code adapters remain deferred until a provider-supported read-only mechanism is verified. No upstream OAuth refresh code or other applications' credentials copied. The separate island-wide multi-provider dashboard remains outstanding.

## Batch 4: Kiri-inspired Capture (initial implementation)

Retain the native shell picker for region/window/display selection and Assistant attachments, and route Win+Shift+S through the same screenshot event and delayed collapse. Explicit capture purpose distinguishes save, private Assistant attachment, and local OCR. Add Copy text to the Capture tools card, with an explicit original Windows tool fallback. Windows OCR runs only on demand in a bounded worker, returns text without saving the picture or contacting a provider, and refuses to replace a clipboard that has changed during recognition. Require an installed OCR language, and report size/engine failures. Cap virtual desktop frame allocations and validate frame geometry before cropping.

No Tauri frontend or upstream updater has been added; this is a native implementation inspired by Kiri. The standalone GPUI snip remains separate pending a common backend and interprocess routing review. Annotation editor, true redaction, QR, scrolling capture, richer history and recording are still outstanding. Test OCR on a real Windows desktop, mixed DPI, hotkey conflicts, cancellation, clipboard behavior and memory limits before publication.

## Batch 5: Quiet-inspired Notes (initial implementation)

Extend the existing native Notes widget, shared with the Assistant, with full-content word search, pin metadata and pin-first display, and explicit UTF-8 Markdown export to the local notes-exports directory using unique filenames. Existing JSON notes remain readable without migration; a damaged or unreadable notes file now blocks writes instead of risking data loss. No upstream source copied. Quiet's current fdl_core, even without Mermaid, brings SQLite, cloud sync, Git, cryptographic and keyring dependencies. Keep this initial batch dependency-free; evaluate a narrow document/editor subset separately before committing to a full-size native editor. Folder/tag management, rendered Markdown, attachments, full-size app and a shared document library remain outstanding.

Capture compilation fix: enable the Windows Globalization projection for language selection and use HSTRING::to_string_lossy for the pinned windows 0.101 crate. These changes address the three observed compiler errors, pending CI.

## Batch 6: Argus-inspired diagnostics (initial implementation)

Retain the existing adaptive collector, file-lock and hardware diagnostics. Capture the highest CPU and private working set process from already available samples, with a bounded 600-sample, ten-minute maximum window. Display the observed recent peak attribution in the expanded CPU and Memory performance panels, including name and PID; no new polling, persistence, administrator requirement or AGPL code. This is a sampled peak, not causal proof. More detailed process history and read-only Assistant diagnostics remain outstanding. Native GPUI compilation and real Windows measurements still required.

## Music regression follow-up

Nexus expanded lyrics now use the same toggle as the closed island. Prefer selected timed lyrics from Cloudtap over a separate LRCLIB search, via a backwards-compatible opt-in loopback request. Validate track identity, order and size; never transfer lyrics on high-frequency spectrum polling. Retry a miss when manually toggled or revisiting a track; retain LRCLIB fallback for older players and unavailable lyrics. Cloudtap desktop must be updated separately. Its main branch also restores a named mutex for the normal UI, keeping helper roles independent.

## Batch 7: Glimpse local speech (experimental initial integration)

Keep the existing lightweight SAPI command/wake grammar unchanged. For explicit draft-only dictation, add an optional on-demand adapter to the Glimpse Speech CLI (MIT declared in its Cargo manifest, transcribe.cpp MIT). Its current Windows backend requires Vulkan SDK and a C++ toolchain, so do not import that build graph or distribute the CLI or model until their licenses, checksums and hardware performance are verified. No executable/model is downloaded or bundled. A user-provisioned binary and local model are required.

To test after the Nexus code passes compilation, obtain a trusted Glimpse Speech Windows CLI and compatible separately licensed Whisper model; set NEXUS_GLIMPSE_EXE to the absolute path of glimpse-speech.exe and NEXUS_GLIMPSE_MODEL to the absolute .bin/.gguf model path before launching Nexus. Optionally set NEXUS_GLIMPSE_LANGUAGE to en, sk, or auto (default). Remove both paths and restart Nexus to restore ordinary SAPI dictation. The binary must be explicitly installed by the user; no automatic search or execution of downloaded tools. See https://github.com/glimpse-hq/Glimpse-Speech for its CLI contract.

Only the existing explicit dictate mode records: 16 kHz mono PCM via WinMM, eight seconds maximum, cancellable on worker, then one-shot JSON transcription with bounded output and a 60-second timeout. The mic is released before inference. No persistent engine/server, audio upload, or Groq call. The text is a draft for review, never a command or auto-send. The temporary WAV is under the Nexus data directory speech/scratch and removed on normal completion/cancellation; a crash or failed cleanup can leave a local WAV, so this is not yet a production-grade private recorder. Sessions are serialized to prevent a wake-to-dictation microphone overlap.

Before release: confirm CLI/model license and checksum, test Windows microphone capture, cancellation, failure cleanup and actual transcription on representative hardware. Benchmark English and Slovak accuracy, CPU/RAM, cold model latency against SAPI and whisper.cpp. Add a first-class Settings selector, model management, silence/end-of-speech detection, and a native backend only after results justify them. No claim of improved accuracy until measured; no change to default wake engine.

## Next independently validated batches

1. EcoPaste-inspired clipboard: retain the existing event listener and DPAPI path; add whole-history deduplication, favorites/groups, privacy exclusions, retention and bounded search. Upstream now uses Go; no Go runtime.
2. AI Usage Bar: MIT provider adapters only, opt-in and read-only; existing Groq responses provide local usage, no artificial inference requests. No credential rotation, token copying to logs or assumed account-wide quotas.
3. Kiri: MIT Windows capture components only; consolidate existing capture paths, then annotations, OCR, QR and scrolling. Recording is a separate optional phase; no WebView2 frontend.
4. Quiet: MIT GPUI-free document engine evaluation, shared Notes storage and migration; keep Nexus's existing rf-gpui runtime, avoid imported GPUI fork, cloud services and unnecessary dependencies.
5. Argus: independently implement selected capabilities via documented Windows APIs; no AGPL source copied or linked into Nexus. Extend existing adaptive collector, file-lock diagnostics and bounded optional history; read-only Assistant queries with consent.
6. Glimpse: evaluate MIT speech backend and separately licensed model weights; retain SAPI fallback. Optional on-demand local dictation; do not link the AGPL app, keep wake detection lightweight, no model downloads or mic access by default.
7. Kiri recording: hardware-assisted encoding where supported, bounded queues, on-demand process role and explicit recording state.

## Release gates

Start from a successful baseline. Check relevant unit tests and Windows smoke tests before publishing; check dependencies and required notices; preserve data and rollback. Measure combined idle CPU and private memory against baseline, no permanent extra process, and no new inference usage for local commands. Keep Cloudtap untouched. Each batch must be separately reversible.

## Unified build validation checkpoint

The seven initial implementation batches are now staged. Focused shell and helper checks for d0abf2d229d6fe878b1eaf06fb3babc5fd0de2b4 succeeded (run 51454291170); this does not validate the GPUI Task Manager or full workspace link. The dedicated nexus-staged-build workflow restores production-compatible Cargo caches read-only, packages the actual unified executable without publishing, checks required bundle files and revision, retains the generated workspace lockfile with the staging artifact for review, and runs native Task Manager history tests. The full build is triggered on this workflow's initial change only, not every integration commit. Do not advance the production branch merely because the standalone shell tests passed.

Remaining acceptance: review resolved lockfile changes; actual Windows interactive smoke tests for the island, Explorer, Task Manager, updater and shell recovery; compare idle CPU/private memory and startup time with the existing release on the same machine; verify Cloudtap single-instance and lyric bridge locally. The Glimpse CLI/model is not bundled or enabled by default. A staging artifact is for testing, not an Update now release. Do not install over a running production shell without a tested backup/rollback.

## Phase 2 — clipboard retention and privacy hardening

Added a Clipboard Settings retention slider (0–90 days, off by default). Unpinned entries expire based on their last copied/reused time on panel open/close or existing clipboard events (no periodic worker); pins and invalid/future timestamps are preserved. Save the updated history before unlinking expired pictures. If a save fails, orphan image files may remain and need later cleanup. This is normal retention, not secure disk erasure. Restoring private text now restores Windows history/cloud opt-out markers; third-party clipboard monitors may still ignore those markers. Reject private non-text before capture, check app exclusions before reading payloads, and cap raw clipboard allocations. Restrict clipboard image reads and deletes to the numeric PNG names produced by Nexus; do not delete files still referenced by another item. Existing legacy private images are not retroactively encrypted. Remaining: groups, distinct favorites, rich-text/plain-text choices, OCR and image-content deduplication.

The unified staging build 51455560219 validates the earlier commit, not this phase-2 change. Focused checks cover the new expiry behavior; Windows interaction and retention cleanup remain to be tested.

## Phase 2 — clipboard organization and exact image reuse

Added optional per-item named groups (40 characters, editable from folder icon; empty removes group), a separate favorite star, favorite filtering and group search via group:name or ordinary words. Existing history files default to no group/favorite/fingerprint. Favorites are organizational only: pin entries to protect them from retention or count limits. Private entries cannot receive groups or favorites. Newly captured public images get a stable candidate fingerprint; only same-source, byte-for-byte identical encoded PNGs are reused, preserving pin/favorite/group and ID. This is not perceptual matching or retroactive indexing of old images. Existing image filenames are never overwritten. Actual UI layout, input focus, capture latency and legacy history compatibility still require testing. Rich text and OCR indexing remain outstanding.

## Phase 2 — formatted text and local image search

Clipboard can now opt into retaining bounded, offset-validated CF_HTML alongside plain Unicode text. Private copies never retain markup; HTML is opaque clipboard data, never rendered or fetched by Nexus. Restore both formats for compatible applications or choose Paste plain text; disabling Keep formatting also restores text only. Old entries do not gain missing formatting. RTF and HTML-only payloads remain unsupported.

An explicit OCR button on public image cards uses the existing local Windows OCR worker, one job at a time; recognized text is indexed into search, not copied or sent to a provider. The decoded image size, OCR text per item, and total index size are bounded. No automatic background indexing; users must choose to index an image. Recognized text is stored in the local clipboard JSON like other public clipboard text. Private metadata is stripped; deleted entries cannot receive late OCR results. Repeated clicks while busy do not spawn workers. The image OCR and formatted paste paths still require physical Windows tests. The previously successful unified build predates these Phase 2 changes.

## Phase 2 — external AI usage (opt-in)

The Assistant usage card now separates Groq, Codex and Claude Code and shows known reset countdowns, expired snapshots and sample age. Groq still uses real response headers only. Codex reads the official app-server account/rateLimits/read via stdio on an explicit refresh, using an already installed, signed-in codex.exe selected via NEXUS_CODEX_EXE (absolute local path). No login, account writes, reset-credit consumption, token reads or inference calls. The subprocess is bounded and closed after the query. Only the Codex bucket is displayed; additional model-specific buckets remain a later refinement.

Claude Code can explicitly configure the packaged assistant/runtime/claude-usage-statusline.mjs as its status-line command with Node and set NEXUS_CLAUDE_USAGE_FILE to an absolute local JSON file in an existing user-owned directory. Nexus reads that same sanitized export only on refresh. The script writes numeric five-hour/seven-day quota fields and sample time, no session content, credentials, or account identity. It does not modify existing Claude settings; users may incorporate the adapter into their existing status line rather than replace it. Missing limits remain unavailable. These adapters require real CLI/version and Windows tests. They do not change the Assistant's sole inference provider (Groq), and do not claim to measure all ChatGPT or Claude web usage.

Official contracts: https://developers.openai.com/codex/app-server and https://code.claude.com/docs/en/statusline.

## Phase 2 — capture editor and irreversible pixel redaction

Capture's Edit area enters a second stage after region selection; drag rectangles in the selected region, R selects opaque redaction, B outline, H highlight, U undo, Enter confirms the flattened screenshot and Esc/right click cancels. Ordinary Area and Win+Shift+S retain their fast capture behavior. The same geometry drives preview and exported pixels; redactions are applied last to the cropped BGRA buffer, so an annotation cannot reveal underlying pixels. The editor never writes or copies the original screenshot; failed flattening cancels instead of exporting the original. The existing screenshot save/clipboard pipeline receives the flattened crop only. Original pixels remain in process/GPU memory during editing; this is not secure memory erasure, nor does it remove other copies already made elsewhere. The editor limits marks to 64 and relies on the existing frame bounds. No new dependencies or idle workers. Physical multi-monitor, DPI, keyboard focus, large-crop latency and export verification are still required. Freehand drawing, arrows, QR recognition, scrolling and recording remain separate work.

## Phase 2 — freehand annotations and QR scanning

The capture editor adds P (pen) and A (arrow), with grouped undo for each stroke, bounded point samples, clipped and cached raster geometry, and the same pixel strips for preview/export. Redaction remains the final opaque layer. Enter and tool changes are ignored during an active drag so an unfinished redaction cannot be omitted by accidental confirmation. Long or overly complex strokes are rejected visibly; the editor remains keyboard-driven. Capture's compact second row is now Text, Edit and QR; the original Windows capture tool remains accessible via Win in the card header.

QR selects a single region and uses rqrr 0.10.1 with the optional image feature disabled. Bound the raw region to four million pixels and at most 4096 pixels per side, reject ambiguous/multiple distinct codes and non-text payloads, and copy decoded text with privacy exclusion markers. No automatic navigation, commands, network, file saving or background scanning. Clipboard sequence is checked before copying. The decoder's input and output are bounded but its internal search does not have a hard deadline; pathological patterns need performance testing. Existing ordinary capture and OCR are unchanged.

rqrr's tagged MIT and ISC notices are retained and packaged; its direct dependencies g2p and lru plus their resolved transitive dependencies still need a license/lockfile audit before a release. See https://docs.rs/crate/rqrr/0.10.1 and https://github.com/WanzenBug/rqrr/tree/v0.10.1. The previous all-green unified build predates this dependency. Tests include a fixed known QR fixture and invalid/blank regions, plus ink clipping and opaque redaction priority. Scrolling capture, recording, GIF export, click-based editor controls and GPUI backend consolidation remain open.

## Phase 2 — manual scrolling capture

Select Scroll in the Capture header, then select a content-only region inside the active window (exclude sticky headers, scrollbars, animations). Scroll down manually and press Ctrl+Alt+F9 after the page settles; repeat with at least 48 rows of overlap. Ctrl+Alt+F10 saves after a successful stitch, Ctrl+Alt+F11 cancels. Shortcuts are registered only for the session and automatically released. Sessions expire after two minutes without saving; a new capture or display change also cancels. No automated scrolling or periodic screen sampling. Each add requires the original foreground window and unchanged window bounds. Exact overlap is found with row hashes and a linear prefix matcher, then verified byte-for-byte; ambiguous or changed regions are rejected without modifying the accumulated picture. Limits: 2 million pixels per input, 12 million pixels output, 16 frames and 16384 output rows. No image is written until explicit save, when the normal PNG/clipboard pipeline is used. This is a conservative manual implementation, not automatic long-page capture. It requires stable pixels, does not remove sticky headers, and may reject many dynamic pages. Actual hotkey availability, DPI, large-image encode and interactive performance need testing. Screen recording/GIF export remain outstanding.

## Phase 2 — bounded GIF region recording

Record GIF selects an explicit content region in the foreground window, then records up to eight seconds of visible screen pixels, at a maximum of five frames per second, downscaled without enlargement to fit 800 × 450. Ctrl+Alt+F10 saves early, Ctrl+Alt+F11 discards; the time limit also saves if at least two frames are available. Switching foreground window, moving/resizing the target, changing display layout, starting another capture or shutting down cancels without exporting the clip. This is visible-screen capture, not a protected window-only graphics stream: other always-on-top content within the region may be recorded. An initial notification explains the limits and keys; a persistent recording indicator and protected-window capture require further UI/backend work.

The worker runs only during recording, uses actual elapsed frame delays, no audio, no raw frame spool, no external process or network. Input max 2 million pixels, at most 40 frames, encoded output max 16 MiB. Successful GIFs are saved to the Screenshots folder under a unique name, not copied to clipboard. gif 0.14.2 is already present in the unified workspace lockfile via image; retain its MIT notice and verify all resolved dependency notices before shipping. Synthetic tests validate color conversion and decoding of a multi-frame GIF. Physical capture, hotkeys, UI layout and CPU overhead remain untested. MP4 recording with audio and hardware-backed encoding remains separate work; do not describe this limited GIF mode as a complete video recorder.
