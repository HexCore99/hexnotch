name: winotch-showcase description: Plan, record, edit, and verify actual WiNotch Windows app feature demos and product intro videos for a portfolio website. Use for full showcase production, individual feature clips, or release-related showcase updates; not for ordinary app development.
WiNotch showcase production
Scope and guardrails
Work against the current local WiNotch checkout and the actual running Rust/GPUI app. Respect repository instructions. Do not modify production code, settings defaults, or dependencies of the app just to stage a recording. Keep any video project and tooling isolated under showcase/.
Do not publish, upload, commit, or push footage without explicit permission. Use synthetic notifications, search results, and other demo data; never expose personal files, accounts, credentials, or messages. Restore temporarily changed settings when finished.
Support three modes: full (intro and all feature demos), intro (reuse existing verified clips when possible), and update (only new/changed or failed clips and dependent compositions). Default to full when unspecified.

1. Discover and plan
   Inspect the current branch, UI views, navigation, settings, shortcuts, and application entry points. Launch using the repo's documented instructions. Verify features in the running app; do not infer availability solely from source.
   Create showcase/feature-inventory.md listing all user-facing features, source evidence, runtime availability, short demo scenario, priority, and recording status. Group related minor settings where appropriate, but keep independently valuable features separate. Mark unavailable, planned, broken, or blocked items with reasons; never imply they are implemented.
   Create showcase/storyboard.md for a 30–45 second product intro: strong opening interaction, concise hero-feature montage, personalization if implemented, and minimal brand closing. Use real footage and repository branding; do not fabricate UI or functionality. Plan a shot list before capturing.
2. Prepare capture
   Check local Windows desktop interaction, Capture plugin availability, and ffmpeg/ffprobe. Use Capture if available and capable of showing the complete notch, including popups and expanded states. If it cannot capture the overlay correctly, use an approved local desktop recorder (e.g. OBS) or report the blocker. Do not claim recordings exist if the capture environment is inaccessible.
   Stage a clean consistent desktop, wallpaper, scaling, theme and window position. Disable unrelated interruptions where safe. Keep cursor visible when it helps explain an interaction; avoid frantic movement. Start with a short test capture and inspect actual frames for overlay clipping, black frames, cursor visibility, scaling and animation smoothness.
   Capture at native resolution and native frame rate; target 60 FPS if genuinely supported, otherwise keep the native rate. Never manufacture motion by upsampling. Retain original captures. Use stable crop bounds within each shot with sufficient margin for the largest expanded state.
3. Record features
   Capture one clean, complete interaction per feature, with a readable starting state and a short hold on the result. Target 5–12 seconds; allow longer for complex workflows. Record enough footage to trim naturally and retain alternate takes only when useful.
   Prefer genuine user input and representative demo data. Avoid artificial UI reconstructions or speed changes that misrepresent behavior. Keep independent feature clips silent, unbranded, without intro/outro cards, and loop-friendly. If seamless looping would distort the feature, use a natural ending instead.
   Save raw footage locally in showcase/raw/. Record or update manifest status immediately after each attempt. On failure, try a sensible alternative or record the exact blocker and continue with other features.
4. Compose the intro
   Use the official Remotion skills when available. Keep editable Remotion source in showcase/remotion/, separate from the Rust application. Use actual captured feature clips, native UI colors, restrained typography, clean cuts, and occasional subtle emphasis. Avoid generic gradients, excessive glow, fake 3D UI, distracting transitions, and long logo reveals.
   Default to 1920x1080, 30–45 seconds, and the source footage's practical frame rate (prefer 60 FPS when genuine). Make the interface readable on a typical website viewport; crop and reframe deliberately. Keep intro understandable without sound. No music by default; only use explicitly authorized or suitably licensed music if requested.
   Preview the composition and render a final MP4 plus optimized WebM. Retain the editable source and exact commands needed for a rerender.
5. Export and optimize
   Preserve original captures; trim and crop using FFmpeg or equivalent. Export H.264 MP4 (yuv420p, faststart) and VP9 WebM for browser delivery. Use sensible quality-based encoding, not a fixed size at the expense of readable UI text. Use a consistent aspect ratio for related clips where feasible without clipping the expanded notch; do not upscale unnecessarily.
   Create poster images from representative frames. GIF is optional, primarily for README usage; use a reduced resolution/frame rate and palette-based conversion when requested. No GIFs by default for website assets.
   Use descriptive kebab-case names, stable paths, and separate raw and delivery folders. Do not overwrite an unrelated existing recording; preserve old versions when updating if needed.
6. Verify and deliver
   Inspect every output using ffprobe for duration, resolution, frame rate, codecs, and file size. Review actual visual frames at start, interaction, expanded state, and end; play back the whole clip when available. Check for privacy exposure, clipped overlays, unreadable text, unexpected jumps, dead time and missing interactions. Never mark a clip visually verified if playback/inspection was unavailable; distinguish metadata checks from visual checks.
   Aim for a compact web delivery footprint, but report actual size and preserve legibility. Check matching MP4/WebM content and poster images. Record every implemented feature or report why it could not be recorded; do not silently skip items.
   Maintain showcase/manifest.json with app version/commit, relative file paths, feature id/title/description, duration, dimensions, FPS, bytes, poster, verification status and blocker (if any). Include intro and feature assets. Add showcase/README.md with rerun/export commands and any remaining manual steps.
   Output layout
   showcase/
   feature-inventory.md
   storyboard.md
   manifest.json
   README.md
   raw/
   remotion/
   intro/intro.mp4
   intro/intro.webm
   intro/poster.webp
   features/mp4/<feature>.mp4
   features/webm/<feature>.webm
   posters/<feature>.webp
   gifs/ # only when requested
   Report what was actually captured/rendered, feature coverage, output paths, sizes, verification results, and blockers. Keep all files local unless the user explicitly asks to share them.
