# HexNotch file search

## Reference and scope

I examined the local RustyFiles checkout at `ce4907ca`. Its MIT license credits Özer Güzel (gelenmedya), 2026. The HexNotch changes are an independent implementation. No RustyFiles source or assets were copied.

In RustyFiles, `rf-app/src/settings.rs` schedules the first index start after five seconds. `rf-win/src/indexer.rs` maintains per-root state. It loads a saved index first and keeps it searchable during catch-up. `usn.rs` reads unprivileged journal records for changed parent IDs. A journal gap triggers a walk. Rebuilds and spinning disks can wait for idle time. Non-journaled roots use a recursive watcher with coalesced refreshes and recovery walks. The service saves snapshots and journal positions.

`rf-win/src/nameindex.rs` walks with a Rayon pool, enumerating IDs through `GetFileInformationByHandleEx` with a FindFirst/FindNext fallback. It interns names in a byte pool and stores parent IDs and flags separately. Ranked queries match distinct names into bitsets, score candidates in parallel, retain up to 600 names, check ancestor visibility and scope, and favor shallower paths on ties. `rf-app/src/quick_search.rs` merges results from indexed roots, scores exact, prefix, word and substring matches, and uses generations to discard late results. `quick_jump.rs` also selects a probe token. Folder-view search has separate Windows Search and cancellable streaming walk fallbacks. The MFT reader and an index constructor exist, but the normal index service builds by walking. The elevated disk-usage path is separate.

## HexNotch decisions

HexNotch already used two background workers, a bounded stream of directory snapshots, temporary blocks, live notifications and a 60-result limit. The old reader sought through the temporary file on every query. It stored a second UTF-16 spelling even for unchanged lowercase names. A common first term could force detailed reads across the entire catalog. Checking the row number modulo 2048 could miss cancellation for sparse matches.

- The scanner keeps the existing rotating traversal and normal Windows permissions. It runs below normal priority, checks for shutdown inside large directories, and skips name-surrogate reparse points. Nested locations keep their scan priority while sharing recursive watches. A 40 ms batch coalesces changed parents and newly copied subtrees. Overflow requests a fresh scan.
- The query worker owns the only catalog. It caches up to 16 MiB of sealed block payloads. The current directory, pending block, directory lookup, scratch space, allocator overhead and temporary compaction storage are additional. Overflow blocks use an anonymous temporary file. Rows occupy 12 bytes instead of 16 and reuse searchable text for unchanged names. Original UTF-16 spelling remains available for mixed case and unpaired surrogates.
- A 64 KiB resident sample estimates which term is rarest. The packed substring search probes that term, checks remaining words and optional parent suffixes, then ranks names. Only competitive hits need a full path. The worker checks for newer requests between blocks and every 512 matches. A query can interrupt compaction before the replacement catalog is installed.
- Search remains session-only. USN catch-up would require a persistent, validated volume and directory ID map, including handling journal resets and access changes. Maintaining that state would change the existing privacy and lifecycle contract. Raw volume access and a second Windows Search catalog are unnecessary for the selected locations. A single query worker keeps typing from spawning CPU-intensive parallel searches.

## Search and launch behavior

The second pass traced `rf-app/src/quick_search.rs`, `quick_jump.rs`, `search_kinds.rs`, `rf-core/src/namefilter.rs` and `rf-win/src/openrules.rs` through to `shell.rs`. RustyFiles has several search surfaces. Some syntax comes from its folder search and some behavior comes from Quick Jump. HexNotch combines these in the existing notch.

- Plain text uses case and accent folding, exact names, stems, prefixes, word boundaries, substring position and unordered words. A mixed folder and filename pass runs only when a multiword name query returns no matches. Explicit parent paths use component boundaries. Wildcards match the full filename. The parser supports extension lists, exclusions and common English file kinds.
- HexNotch reorders the 60 best candidates using existing recent apps and favorites. RustyFiles keeps counts and learns per-query choices. HexNotch stores no new history.
- Up and Down wrap in the result list. Ctrl+Enter reveals a file or folder through the Windows Shell. An early Enter can activate the first reply within one second while the same query and Search window are active. Tab remains a category shortcut. RustyFiles' own preview, file manager, custom association rules and multilingual kind vocabulary are outside this implementation.
- Direct programs start in their containing directory. Newly created program shortcuts store that directory. Existing shortcuts retain their own arguments and working directory. Documents use Windows associations, with the app chooser for unknown types and missing handlers. No process-wide directory changes are made.
- To run the Windows launch regression, use `cargo test --locked executable_reads_its_own_relative_assets -- --ignored`. It compiles a temporary windowless executable under a Unicode folder and checks relative asset access through Apps, Files and a generated shortcut.

## Paired measurements

Windows build 26300, optimized isolated Rust backend binaries, HexNotch `f117843` and the local changes. Three alternating baseline/candidate pairs. Values are medians across runs. Query values use the median of 13 calls per run. No GPUI, Shell app enumeration or icon loading is included.

| Workload | Before | After |
| --- | ---: | ---: |
| Construct 1 million synthetic entries, wall time | 176 ms | 92 ms |
| Construction process CPU time | 172 ms | 94 ms |
| Process private bytes after construction | 2.15 MiB | 23.63 MiB |
| Working set after construction | 6.30 MiB | 26.27 MiB |
| `sample-1912-98.pdf` | 3.23 ms | 1.95 ms |
| `912-` | 3.74 ms | 2.13 ms |
| `s` | 28.30 ms | 16.36 ms |
| `nonexistent` | 3.05 ms | 1.83 ms |
| `98.pdf sample` | 11.51 ms | 4.44 ms |
| Simulated 18-prefix burst | 21.70 ms | 19.02 ms |
| Warm filesystem scan to ready | 18.59 ms | 19.09 ms |
| File creation to directory update | 75.92 ms | 41.62 ms |

The synthetic build generated 10,000 directories with 100 lowercase `sample-{folder}-{file}.pdf` names each. This favors spelling reuse. The burst requested cancellation after 1 ms for each prefix except the last. It measures cooperative cancellation, excluding keyboard and display latency. The filesystem scan used 101 directories and 20,000 empty mixed-case Unicode files, including 10,000 in one directory. Scan CPU readings were 15.6–31.3 ms for both versions, too coarse to distinguish. Each two-second idle watcher sample registered zero additional process CPU ticks. This cannot establish full-app idle usage. The temporary file cache is outside the private-byte measurement.

Read-only top-level enumeration worked on C, D, H, I and J. D's System Volume Information returned access denied and was skipped. No removable drive was available. Automated tests cover scoped paths, relevance, subtrees, malformed UTF-16, cache and spill behavior, cancellation, favorites, executable categories and rescans. Full application startup, cold full-drive scans, long-duration idle behavior, physical hotplug and animation pacing remain unmeasured. If a location is unavailable at startup or a watch cannot be installed, use Re-scan after access returns.
