# Nexus integration rollout

This branch is isolated from the publishing branch so an active release build is not cancelled. No upstream applications, independent updaters or additional always-running processes are to be installed.

## Batch 1: Fend

Use the dependency-free MIT fend-core 1.5.9 (pinned, upstream license retained) for shared advanced calculation previews in island Search, HyperSearch and Assistant. Prefix with '=' for explicit calculator mode; familiar arithmetic still uses the existing parsers as fallback. Automatic detection is limited to recognizable functions, conversions and numeric powers. The context is ephemeral, RNG disabled, no exchange-rate handler, and the evaluation has cooperative interruption and input/output bounds. No inference call for recognized calculations.

Before merging: resolve both Cargo graphs, review generated lockfiles, run the nexus-calc tests and existing Search/Assistant tests, and measure latency for malformed and large inputs. A cooperative deadline is not a hard execution limit; move preview computation off the UI thread if profiling shows a stall. Preserve date, decimal-comma, ordinary search and existing Assistant behavior. Test direct and voice command routing, units, invalid input and exact large values. The existing workspace lockfile may be stale independently of these changes; regenerate it with Cargo rather than inventing unrelated resolved dependencies.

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
