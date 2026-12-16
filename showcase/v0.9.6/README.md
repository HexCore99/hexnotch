# WiNotch 0.9.6 film library

Open [the local gallery](index.html) for the introduction and 92 playable demonstrations. Search for new, updated or reused to filter the cards. [Manifest](manifest.json) paths resolve relative to this directory. Keep the parent showcase alongside it for reused media. [Inventory](feature-inventory.md) includes unavailable scenarios. [Change notes](CHANGELOG.md) explain replacement decisions. [Storyboard](storyboard.md) includes the recording list and final timing.

## Delivery

Use intro/intro.mp4 or intro/intro.webm with intro/poster.webp. The silent 1920 × 1080 film runs 43.28 seconds at 60 fps. For demos, pair the matching MP4 and WebM under features with the WebP under posters. The manifest gives exact bytes and dimensions per file. Use the action and stable ID for integration. A replacement keeps its old ID even when the filename changed. Skip deferred rows.

The three ambient cycles are cropped to 288 × 108. Let them loop at native speed. Interaction clips hold the result and reset on replay. Use muted inline playback with controls or a visible replay option. Preserve aspect ratio and use contain to keep both drop targets visible. The feature MP4s are generally smaller than their VP9 counterparts. Only the delivery files are needed for playback.

## Capture and evidence

The smoke test and source takes are in raw. The 1920 × 1080 desktop used the prior pale backdrop, actual cursor, isolated app data and native Windows interactions. FFmpeg captured lossless RGB regions at a 60 fps target. The MP4s retain variable source timing. The clock mark updates at its own cadence. No interpolated motion was added.

The Atlas examples were seeded in a separate WiNotch history database. Atlas Notes is a purpose-built standalone Windows Forms application in tools/Board.cs. It receives actual Windows drops into a text field or attachment area. The received content is under receipts. These tests establish compatibility with this receiver at standard privileges. Other apps may choose different drop formats. The shelf uses a separate file receiver. No user clipboard content was needed.

Both delivery formats were fully decoded and visually sampled throughout. QA includes paired frame grids, a poster sheet, transfer checks, baseline SHA-256 comparisons and verification.json. The grids sample ten frames per demo and forty per intro format. A second film sequence samples once per second. These are sampled visual checks, not a manual inspection of every frame.

## Editing

Open remotion/src/Composition.tsx to edit the sequence. The nine sources are in remotion/public. From remotion run npm.cmd ci if dependencies are missing, then npx.cmd remotion studio. Render to a fresh filename with the following command.

    npx.cmd remotion render WiNotch096 ../raw/revision.mp4 --concurrency=4 --crf=13 --image-format=png

Use a fresh working copy for revised deliveries. tools/export.py skips existing encodes. Its process function takes a clip name and optional raw source path. tools/cuts.py holds crops and trims. From the version directory regenerate and test the library with Python, FFmpeg, FFprobe and the parent showcase Pillow environment.

    python tools/inventory.py
    python tools/gallery.py
    python tools/verify.py

The capture scripts require an idle 1920 × 1080 Windows session, the locked build, an isolated staging directory and no other running WiNotch instance. They move the pointer and send input. The original session was reopened after capture. No publication or website changes were made.
