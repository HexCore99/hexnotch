# Geometry and motion review

## Shape

`src/appearance.rs::Layout` defaults to 160 × 30 closed and 505 × 264 open. `src/notch_geometry.rs` supplies the 64 × 8 collapsed strip, 30 header and 35 footer in logical pixels. Derive available content from actual page height and reserved space, including the Pomodoro prompt. Test minimum page height and user overrides. The fallback `EXPANDED_SIZE` is distinct from the user's open dimensions.

Check `src/ui/notch.rs` for `shoulder`, `shoulders`, `visible_bounds` and body radii. Attached shoulders are capped at 12 and limited by height. Floating removes them. Compare closed/open radii, square edges, gap and panel clipping against the Settings preview and native region in `src/windows/window.rs`. Look for seams over a contrasting background, including during asymmetric volume stretch.

## Timing

- Separate intent delays from travel time. `AnimationSettings` defaults to 250 ms hover, 1000 ms leave and 2650 ms popup. The Settings sliders edit these three. Expansion and shrink default to 800 and 750 ms.
- `src/ui/animation.rs` uses smoothstep. Width changes rebound at 68% of duration with bounded overshoot. Height-only changes stay monotonic. Reverse halfway to check continuity and inspect the final strip for a snap.
- The 480 ms page transition fades out, swaps content at 240 ms and fades in. Check outgoing clipping, rapid navigation, empty states and late artwork. Verify that hover dismissal respects an active shelf drag and that keyboard navigation stays open without pointer movement.
