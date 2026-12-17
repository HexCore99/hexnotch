---
name: winotch-testing
description: Plan or run HexNotch Windows regression checks, native interaction tests, screenshot comparisons, animation inspections and performance or compatibility verification.
---

# Choose evidence for the change

- From the repository root on Windows x64, use `cargo test --locked` for the normal suite. Focus with `cargo test --locked ui::animation`, `cargo test --locked ui::notch::navigation`, `cargo test --locked windows::display` or `cargo test --locked appearance::`. Confirm matching tests ran. `cargo test --locked --test task_manager_worker` exercises subprocess sampling, re-sort and EOF shutdown.
- List live tests with `cargo test --locked -- --ignored --list`. Inspect the selected test and run only the relevant filter with `-- --ignored`. Shell transfers use disposable fixtures and optional `WI_NOTCH_TEST_DROP_ROOT`. Toast activation needs `WINOTCH_TEST_APP_IDS`. Explorer restart plumbing and launching Task Manager require an interactive desktop.
- For live work follow [launch and visual checks](references/desktop.md). Record the Windows 11 x64 build, executable, identity, elevation, display scaling and settings. Reproduce on baseline and candidate with matching inputs. Verify changed behavior, a nearby unaffected path and cleanup.
- For performance regressions compare release builds with the same idle and active workloads. Use the companion [measurement protocol](../gpui-performance/references/measure.md) for process metrics, GPU and pacing evidence.
- Report pass, failure or untested per scenario, with command, actual observation and local artifact paths. Distinguish simulated input, native desktop results and physical hardware coverage.
