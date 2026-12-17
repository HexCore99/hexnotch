---
name: winotch-design
description: Design or review HexNotch visual changes to the notch, panels and Settings, including themes, shape, interaction feedback, motion and accessibility.
---

# Preserve HexNotch's visual language

- Start with the adjacent live panel and its Settings preview. Treat `showcase/` as historical imagery. The compact clock, minimal strip and expanded panel share a centered top anchor. Keep the reading order clear between header, page content and footer. Reuse existing SVG paths via `src/icons.rs`, navigation controls, scrollbars and `PressFeedback`.
- In `src/appearance.rs` use `Background::color`, `ink`, `muted` and `accent` for theme roles. Light reverses text contrast. Wallpaper draws from `src/windows/wallpaper.rs`. Glass uses alpha 210 in both body and shoulders. Keep `Background::THEMES`, serialized variants and `src/ui/settings/appearance.rs` previews consistent. Charcoal displays as Graphite.
- For shape, spacing or transitions consult [geometry and motion](references/geometry.md). Keep navigation targets stable while content changes. Preserve selection on re-entry and distinguish hover, pressed, selected, keyboard focus and unavailable states with cues beyond hue.
- Inspect Light, Black and the affected dynamic themes over bright and dark desktops. Check composited text and icon contrast, truncation with long labels, keyboard reachability and focus visibility at high scaling. For new decorative motion follow `cx.reduce_motion()` in `src/ui/button.rs` and `music_player.rs`. Preserve the action and final state when skipping motion.
