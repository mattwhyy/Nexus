# Island UI and shortcut audit

Source review across all 15 available panel implementations; physical Windows screenshots, DPI, input and performance checks are outstanding. Keep the existing user-selected tab order and theme. Do not invent extra decorative buttons or icons that have no action.

| Tab | Review / action |
| --- | --- |
| AI Assistant | Native icon toolbar, transcript, usage, capture and mic inspected. Expose managed neural voice and reply backend in unified Settings (previous early return skipped the speech controls). |
| Music | Move captions from timestamp row to the volume / EQ action group, enlarge glyph; retain Cloudtap's playback clock and waveform. No lyrics toggle on empty player. |
| Calendar | Month navigation, Today, reminder add/remove already use controls; keep month and agenda grouping. |
| Todo | Completion, add/remove and folded completed tasks; add semantic clear icon. |
| Notes | Search glyph, new note and open-full-window control; keep edit/preview and note metadata. |
| Capture & Convert | Group screenshot, tools and recording tiles, meaningful icons, separate recent captures, folder and explicit Windows capture; use existing authenticated Nexus Explorer multiselect picker. |
| File shelf | Keep/drop/convert zones, grouped action bar; give clear a trash icon. |
| Clipboard | More card room for actions, shrink search before hiding filters, clip hit regions as well as artwork. |
| Notifications | Existing refresh/clear toolbar and clipped scrolling rows retained; refresh hover target defined. |
| Widgets | Weather, timer, drives already separated; drive routes open Nexus Explorer. |
| Wallpapers | Preserve gallery, filters, daily toggle and retry; image cards already communicate choice. |
| Search | Search field, results, recent entries and open-folder action reviewed. Route internal folder and known system app targets to Nexus. |
| Task Manager | Keep resource tiles, search, sort and safe end-confirm flow; full launch uses Nexus Task Manager. |
| Screen time | Preserve summary, day selector, app breakdown and clear confirmation. |
| Quick Controls | Preserve volume, brightness, output selectors and status toggles with semantic glyphs. |

## Keyboard behavior

- Existing bare Win, Win+1–9 (+Shift), Win+L, Win+S, Win+Shift+S, Ctrl+Shift+Esc hook paths reviewed; Windows Win+E/D/L behavior and explicit originals are preserved.
- Assistant Ctrl+Alt+Space remains reserved. Configured search/capture chords cannot shadow that or Windows-key chords. Legacy Ctrl+Space and Ctrl+Shift+S conflict with Explorer's toggle-selection and shelf actions and are projected to Ctrl+Alt+F6 and Ctrl+Alt+F12 respectively, without rewriting config on read.
- Capture shortcut registration is per session, not idle. Scroll add/save/cancel normally Ctrl+Alt+F9/F10/F11; recording save/cancel normally Ctrl+Alt+F7/F8. Try Ctrl+Alt+Shift, Ctrl+Shift and Alt+Shift variants if needed. Display actual assigned chords. Release on cancellation/finish. If all alternatives are unavailable, explain the conflicting F-key rather than claim success.
- Explorer's GPUI local keymaps and custom bindings still need physical testing, including elevated windows and installed third-party driver/app shortcuts. No system-wide registry replacement or arbitrary application hook is introduced. Third-party custom dialogs and explicit Windows original launch paths remain supported.

## Manual acceptance

At 100/150/200% DPI, normal and smallest allowed sizes: visit each enabled tab, check labels, focus, hover, scroll, drag, disabled states, empty states and long text. Test capture with primary chords occupied, verify fallback labels, add overlapping frames and save, cancel and retry, switch from recording to scroll capture. Open converter with multi-select, cancel, explicit Windows picker fallback, warm and cold Explorer. Open folder from captures, search, drives, shelf and settings; open Task Manager by key, search, taskbar, and island. Verify AI settings show Install voice in the unified GPUI page, confirm download, select Auto/Piper, try wake replies offline and verify fallback with a missing model. No claim that these native acceptance tests have already passed.
