# Nexus visual consistency

Desktop windows use the same GPUI TitleBar component, 40 DIP height, transparent divider and current theme palette. Keep Windows caption hit testing and system snap behavior. Compact Explorer content rows may still be compact; caption controls keep their normal height.

Menus: 12 DIP surface corners, 8 DIP row corners, theme-aware hover/pressed fills, no decorative thin border on solid menu surfaces or dropdown triggers. Preserve keyboard navigation, disabled states, selection marks and existing glass materials. The taskbar and desktop menu share one flyout renderer; the Explorer context and selection menus use GPUI.

Notification controls use circular icon buttons and clip hit regions as well as painted rows. Assistant navigation mark is static; interior orb motion has a continuous 12-second period. Plain Open/Launch commands resolve installed Windows app names, with no inference call or shell command parsing.

Windows visual regression checklist: Explorer, Settings, Task Manager and preview caption buttons at 100/150% DPI, active/inactive/maximized; light/dark theme; native Snap Layouts; dropdown keyboard navigation and outside-click close; notification hover at scroll edges; floating vs attached pills; launch Cloudtap and NVIDIA App without Groq usage.

Music transport uses the standalone Cloudtap 24-unit glyph shapes, 20-point icons and 28/40-point button surfaces; keep Nexus colors and native media actions. Use matching 3-point rails and round accent thumbs. Assistant messages retain chat bubbles, but verified action receipts are inline activity rows with an icon and status, not speech bubbles. Local receipts replace redundant final text, and the composer uses the Calendar/To-do borderless focus fill. Leave clear gutters around the transcript and its scrollbar.
