# Nexus and Cloudtap development backlog

Scope: personal daily-use apps. Batch several useful improvements per release, avoid low-value features, preserve existing data, keep the apps independently usable. Do not equate committed code with tested or published code. Continue source work in batches while Matt is away; collect a single consolidated hands-on test plan. The final speech engine and hardware-dependent performance decisions remain conditional on measurements.

## Current batch: implemented, needs verification
- [ ] Nexus voice: test the native Windows speech engine through the temporary SAPI/.NET host, wake phrase, microphone toggle, cancellation and offline actions. Measure recognition, latency and resource usage.
- [ ] Nexus offline app lookup, typo tolerance, local calculations, music and volume commands; ensure no provider requests or history uploads.
- [ ] Both apps: test update UI, progress, failure reporting, rollback, clean install and restart. Verify the published Nexus ZIP includes the shared updater helper.
- [ ] Cloudtap: Windows and iOS resolver retries, queue behavior on service outages, local search and stable tray identity.
- [ ] Nexus: measure Cargo timings and cache improvements; compare against 5m32s warm hosted-runner compile from run 51164120794 (cached dependencies and compiled artifacts).
- [ ] Cloudtap: verify the event-driven companion listener works with Nexus and shuts down without polling.
- [ ] Compile on Windows and smoke-test before marking complete. Batch iOS changes for an explicitly authorized build.

- [ ] Verify the registered Cloudtap fast-launch path and compare app lookup timings (local debugger log); fallback remains unchanged.
- [ ] Cloudtap: compare stream preparation time before/after overlapping HLS init and media downloads, including MP3/progressive sources and slow connections; check for regressions in underruns.
- [ ] Cloudtap: verify local selection wins over pending remote restore; disconnect during session upload, reconnect, and confirm the latest local session is retried rather than lost.

- [ ] Verify explicit voice/typed folder commands resolve redirected Windows known folders and open Nexus Explorer without Groq. Check aliases against installed app names.
- [ ] Verify native search refresh throttling (15 seconds between opens) and low-ranked app typo suggestions in GPUI Search. Exact matches must still win.
- [ ] iOS: verify immediate ranked Likes matches, combined artist/title searches, deduplication and cancellation of stale network results.
- [ ] iOS: test Storage settings, cache statistics and 250 MB–4 GB budget; active/upcoming tracks may exceed the soft limit. Cache policy unit tests passed on Linux Swift; AVFoundation/device verification pending.
- [ ] Desktop Mix: verify stretch-deck failure falls back to one ordinary transition using existing segments, retaining stream report metadata.

- [ ] Nexus: corrupt a test copy of shell settings and verify the last valid snapshot is used at startup. Restore through Settings and check the damaged original is preserved.
- [ ] Cloudtap: verify atomic config saves and recovery of non-secret preferences; sign-in and connection details must not be restored from a backup.
- [ ] Test "Like this song" by voice and text while Cloudtap is playing, after a track change, without Cloudtap running, with an old companion build, and on an account-write failure. No successful receipt before SoundCloud confirms the like; no Groq request. Check slower polling when disconnected.

- [ ] iOS: inspect the static scrubber thumb, absence of halo/trails, and crisp lavender/white timed lyric shimmer on the phone. Check Reduced Motion, scrubbing, track transitions and waveform/ribbon preservation.
- [ ] Nexus: verify recency breaks ties in island Search without overtaking stronger matches or introducing stale targets.
- [ ] iOS: verify missing artwork variants cool down for five minutes and cached lower-resolution covers appear immediately; transient failures must still retry.

- [ ] Test Nexus on-screen lyrics: default off, saved opt-in, music-tab toggle, voice and typed enable/disable, integrated shape animation and no separate caption window, resize/DPI/multi-monitor behavior, seek/track changes, pause, instrumental gaps, no lyrics, fullscreen and reduced motion. Verify the inline panel and overlay share a lookup. The first implementation estimates individual word timing from LRCLIB line timestamps; compare with Cloudtap's timed-word lyrics and consider sharing corrections through the companion later.
- [ ] Verify cold Win+E restores the saved Nexus Explorer workspace and active tab with Continue selected, without leaving Explorer running in the background. Explicit folder launches and New Tab/Pages startup preferences must remain unchanged.

- [ ] Cloudtap desktop/iOS: test same-millisecond session revisions, offline upload retry, remote restore interrupted by local selection/seek, and exit during pending restore. Verify a rejected old state does not create a repeated upload loop. A failed restore must preserve the previous playable session.
- [ ] Nexus screen lyrics: measure redraw CPU with cached word layout, move the taskbar/work area while lyrics play, and verify full-line fallback for right-to-left text.
- [ ] Run the optional locked Windows `tools/Benchmark-Build.ps1` on a machine with LLVM and MSVC. It records isolated cold, no-op and warm-dependency rebuild timings for both linkers without touching the usual target cache. Requires sufficient disk space for two complete Cargo target directories. No benchmark was run on the device yet.

- [ ] Notifications: confirm Windows snapshots remain stable when enumeration order changes; test notification identity changes, center-only unread badges, single dismiss/clear all confirmations, permission revocation and reacquisition. Investigate actual toast delivery and identity registration on Windows; no device result yet.
- [ ] Cloudtap iOS: verify zero-length or missing cache files are rejected and missing synced local overrides resolve normally. Offline AAC eligibility restrictions remain unchanged (no preview, blocked, expired authorization or protected-media fallback).
- [ ] Cloudtap desktop: verify bounded initialization/media segment retries on network interruptions, 403/404, 429 with short/long/absent Retry-After, and dropped preloads. Measure underruns and transitions on slow connections. Existing retry-policy tests are present but desktop execution remains pending.

- [ ] Verify spoken calculations (whole operands 0–1000, plus/minus/times/divided by/percent of), including wake-only boundaries and division by zero. Dictate is a separate one-shot draft; no automatic sending or image attachment. Confirm microphone stops on tab close.
- [ ] Desktop Cloudtap: confirm paused playback does not start preloads or request the faster playback repaint timer; systemic resolver errors must stop automatic queue skipping.
- [ ] Check the corrected Nexus update notification and default settings header branding.

## Release test order
1. Confirm the new Windows build completed and its revision matches the release. Preserve current user data and any local Git changes. Update Nexus and desktop Cloudtap through their ordinary updater; use the existing recovery path if an update fails.
2. Smoke-test desktop startup, taskbar/start/search/Explorer/Task Manager, notification access, settings, and ordinary music playback before opt-in features.
3. Test assistant mic and wake commands, arithmetic, folder/app launches, companion likes, dictation drafts and screen lyrics. Check privacy and idle resource usage.
4. Test playback transitions, interrupted network, session recovery and cross-device handoff. Inspect the new diagnostics.
5. Keep the entire iOS batch for one explicitly approved Codemagic build; test playback, cache limits, search, lyrics and scrubber together.
6. Only after comparing real speech accuracy and hardware benchmarks decide on direct speech integration, linker defaults and further performance tuning. Visual acceptance requires actual Windows/iOS renders.

## Next: Nexus
- [ ] Replace the temporary speech PowerShell host with direct integration after choosing the recognition engine. No permanent PowerShell speech process.
- [ ] Verify staged spoken arithmetic, explicit reviewable voice question drafts, known folders and confirmed Cloudtap likes. Retain opt-in listening and typed/offline routes.
- [ ] Measure cold/warm first-open latency of Start, Search, Explorer and Settings; improve without making heavy runtimes permanently resident.
- [ ] Profile idle CPU/RAM, background polling, unnecessary repaints and process lifetimes.
- [ ] Improve remaining file/settings search ranking and typo tolerance; island search recency tie-breaking is staged.
- [ ] Verify staged cold Win+E restoration, existing session persistence, split panes and tab marks; no duplicate restoration subsystem.
- [ ] Audit notification delivery, shortcuts, Windows fallback, visual consistency and visible legacy labels.
- [ ] Build speed: identify costly crates/linking from Cargo reports, compare LLVM lld-link with MSVC using the staged isolated benchmark (cold, no-op and warm-dependency rebuild), improve cache reuse, audit unused inherited features and dependencies. Keep the unified executable.

## Next: Cloudtap
- [ ] Measure and improve time-to-first-audio, preload and gapless behavior.
- [ ] Refine Mix transition timing, quality and fallback decisions.
- [ ] Improve synchronization and existing cross-device session handoff; verify waveform/analysis/history sync.
- [ ] Improve eligible offline playback and cache lifecycle without bypassing restrictions; iOS storage limit controls staged.
- [ ] Audit desktop/iOS visuals, artwork caching, idle rendering and resource use; iOS local search parity staged.

## Shared
- [ ] Regression tests and reproducible build checks before updates.
- [ ] Verify staged shell and Cloudtap preferences recovery; audit Explorer settings backup and recovery separately.
- [ ] Continue useful Nexus–Cloudtap integration without requiring either app for the other to function.
- [ ] Eliminate visible terminals during ordinary use.
- [ ] Keep iOS build minutes economical: no automatic iOS builds.

## Follow-up after live testing
- [ ] Verify native Task Manager window inspector: pick point, list hidden/cloaked candidates, compare window and DWM bounds, copy PID, inspect owning process (including Discord).
- [ ] Test wake-only and continuous commands, NVIDIA alias, spoken numeric normalization, single microphone toggle, dictation and local spoken replies with recognition suppressed during playback. Measure false accepts and actual latency; choose final speech engine before removing temporary recognition host.
- [ ] Verify integrated island lyrics at 60 Hz target, shape transitions and unchanged clock typography; no bottom-of-screen caption.
- [ ] Test desktop EQ at different window sizes and DPI; normal profiles plus real track/artist assignments on both platforms, track precedence, defaults, and deck transitions. Check existing assignments survive the removal of artist-inspired presets.
- [ ] Finish legacy taskbar window-title branding audit.
