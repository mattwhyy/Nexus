# Nexus and Cloudtap development backlog

Scope: personal daily-use apps. Batch several useful improvements per release, avoid low-value features, preserve existing data, keep the apps independently usable. Do not equate committed code with tested or published code.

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

## Next: Nexus
- [ ] Replace the temporary speech PowerShell host with direct integration after choosing the recognition engine. No permanent PowerShell speech process.
- [ ] Extend voice to useful folders, Cloudtap likes, spoken arithmetic and explicitly requested AI questions; retain opt-in listening and typed/offline routes.
- [ ] Measure cold/warm first-open latency of Start, Search, Explorer and Settings; improve without making heavy runtimes permanently resident.
- [ ] Profile idle CPU/RAM, background polling, unnecessary repaints and process lifetimes.
- [ ] Improve file/settings search ranking, recency and typo tolerance where missing.
- [ ] Verify and improve Explorer tab/folder restoration.
- [ ] Audit notification delivery, shortcuts, Windows fallback, visual consistency and visible legacy labels.
- [ ] Build speed: identify costly crates/linking from Cargo reports, compare LLVM lld-link with MSVC on equivalent warm/cold builds, improve cache reuse, audit unused inherited features and dependencies. Keep the unified executable.

## Next: Cloudtap
- [ ] Measure and improve time-to-first-audio, preload and gapless behavior.
- [ ] Refine Mix transition timing, quality and fallback decisions.
- [ ] Improve synchronization and existing cross-device session handoff; verify waveform/analysis/history sync.
- [ ] Improve eligible offline audio caching, storage limits and cleanup without bypassing restrictions.
- [ ] Bring search improvements to iOS where needed; audit desktop/iOS visuals, artwork caching, idle rendering and resource use.

## Shared
- [ ] Regression tests and reproducible build checks before updates.
- [ ] Verify settings backup and recovery; add missing parts.
- [ ] Continue useful Nexus–Cloudtap integration without requiring either app for the other to function.
- [ ] Eliminate visible terminals during ordinary use.
- [ ] Keep iOS build minutes economical: no automatic iOS builds.
