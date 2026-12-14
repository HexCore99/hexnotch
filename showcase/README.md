# WiNotch | Website films

Open [index.html](index.html) locally. Search for a page or action, play a loop or download a single format. The gallery needs no server. Use the relative paths in [manifest.json](manifest.json) for integration.

| Deliverable | Runtime | MP4 | WebM | WebP |
| --- | --- | --- | --- | --- |
| [Introduction](intro/intro.mp4) | 38 s | 4.41 MB | 4.37 MB | 45 KB |
| 72 independent feature clips | 5.2–9.9 s each | 5.29 MB | 7.04 MB | 1.19 MB |

The two complete video sets and posters total 22,335,963 bytes. The 1080p intro plays at 60 fps. The feature recordings use native 800 × 400 crops or 1000 × 860 for Settings. Desktop capture targeted 60 fps. Variable timing is preserved, with average MP4 rates ranging from 51.1 to 60 fps. There is no optical flow, time compression or audio. Some clips end on a held result and restart with a cut.

## Scope

Production used the local Windows debug build of 0.8.3 on main at 72e60593e2e448276021504bad7870594828133c. The app ran with a temporary LOCALAPPDATA profile. No Rust application changes were made. Capture's native Windows workflow allowed an existing recorder. FFmpeg gdigrab recorded the real topmost GPUI surface, native cursor, input and popups. A separate plain backdrop covered the desktop. The pointer and the portable Windows startup entry were restored. Only the demo profile was used for persisted preference, task and history changes.

The sample history, city choices, project documents and session topics are staged inputs. AtlasPad is a small local test application launched from Search. The two white boxes under File Shelf are an external drag source and destination. The drop target copied three real sample files. The local media player supplies synthetic track metadata and a quiet test waveform. Process names, graphs and clock values come from the running desktop. Clock times vary between takes. The close-process video stops at confirmation.

[Feature inventory](feature-inventory.md) maps 93 grouped scenarios to code, with 72 reviewed and 21 blocked or deferred. This is a scenario count, not a percentage of product functionality. Some settings are grouped. The update check returned the current version. Notification access and destructive actions on personal data were excluded. Real reminder deadlines, device events, Windows shell and clipboard isolation, elevated restart and an installable newer build remain dependencies. The inventory identifies the reason for each gap.

## Review

The smoke capture and inspection frames are in raw. The original lossless RGB recordings and the final Remotion master are retained there. The first intro edit is in raw/draft. The failed minimal-strip hover, shelf collapse, initial low-level visualizer and alternate page toggles are excluded from the gallery. The first music discovery still that exposed an unrelated session was discarded. The newer takes show the strip opening, the three-file transfer, visible bar movement and the page returning to the dock.

Each pair has FFprobe metadata and decoded sample grids in qa. Five evenly spaced frames per clip and twenty per intro were extracted per format. Visual review used sampled frames across formats, supplemented by focused checks. It did not include a person watching every second. The verification script compares the decoded grids, stream dimensions, poster sizes and MP4 faststart order. See qa/posters.png for the poster sheet. Capture attempts and bounds are in raw/log.jsonl. Only intro, features and posters belong in website delivery. Keep profile, raw, qa and the tooling local.

## Edit and re-export

Run in PowerShell from showcase. The installed project uses Remotion 4.0.549, Segoe UI and seven local excerpts in remotion/public. Use a fresh output path to keep the approved master. On this machine the bundled Remotion FFprobe required an ordinary Windows terminal outside the sandbox.

```powershell
Set-Location remotion
npm.cmd ci
npm.cmd run dev
# In a second terminal in showcase/remotion
npx.cmd tsc
npx.cmd remotion render WiNotch ../raw/revision.mp4 --concurrency=5 --crf=13 --image-format=png --log=error
Set-Location ..
```

The following rebuilds in a fresh output folder so approved deliveries remain untouched. For an individual feature substitute its video filename stem. The scripts use Python and FFmpeg with libx264, libvpx-vp9 and libwebp on PATH.

```powershell
New-Item -ItemType Directory revision
python -c "from tools.export import *; os.chdir('revision'); process('intro',Path('../raw/revision.mp4')); process('focus',Path('../raw/focus.mkv'))"
```

The catalog reads reviewed filename mappings and qa metadata. Use these commands from showcase after reviewing any changed footage.

```powershell
python -m pip install --target tools/lib pillow tkinterdnd2
python tools/catalog.py --final
python tools/verify.py
python tools/gallery.py
```

## Capture notes

The input plans are for one 1920 × 1080 Windows desktop at 100% scaling and this exact checkout. They drive the real pointer and keyboard. Use a dedicated session without private notifications or active media. Build with `cargo build --locked` from the repository root. Work in a fresh copy of showcase beside the target folder, with an empty raw directory and a fresh profile. The recorder refuses to overwrite takes. Recheck actual layouts before reusing positions on another display. Example commands from the repository root follow.

```powershell
python showcase/tools/stage.py
python showcase/tools/stage.py first
python showcase/tools/stage.py core
python showcase/tools/stage.py panels
python showcase/tools/stage.py minimal
python showcase/tools/stage.py idle
python showcase/tools/stage.py extra
python showcase/tools/stage.py shelf
Push-Location showcase/tools
C:/Windows/Microsoft.NET/Framework64/v4.0.30319/csc.exe /nologo /target:winexe AtlasPad.cs
Pop-Location
python showcase/tools/stage.py pickups
python showcase/tools/stage.py details
python showcase/tools/studio.py music
python showcase/tools/studio.py pulses looping
python showcase/tools/export.py focus search
```

The stage creates synthetic content under profile. Music requires Edge with Windows media integration. The registration backup is restored on normal completion and handled exceptions. Avoid interrupting a live desktop take. Do not publish the staging directory.
