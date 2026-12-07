# Highlight

[Русский](README.md) | **English**

[![Windows 11](https://img.shields.io/badge/Windows-11-0078D4)](https://www.microsoft.com/windows/windows-11)
[![Rust Edition 2024](https://img.shields.io/badge/Rust-Edition%202024-CE422B)](https://doc.rust-lang.org/edition-guide/rust-2024/)
[![Win32: windows-sys 0.61.2](https://img.shields.io/badge/Win32-windows--sys%200.61.2-087E8B)](https://docs.rs/windows-sys/0.61.2/)
[![GPUI 0.2.2: smoke test](https://img.shields.io/badge/GPUI-0.2.2%20%28smoke%20test%29-B76E00)](https://docs.rs/gpui/0.2.2/)
[![DSH >=0.2.2-rc.5](https://img.shields.io/badge/DSH-%3E%3D0.2.2--rc.5-4B32C3)](https://github.com/deepseek-ai/deepseek-harness)
[![ISC license](https://img.shields.io/badge/license-ISC-568814)](LICENSE.md)

Highlight is a lightweight screen annotation tool for Windows 11. Draw directly on the screen, then open the built-in Snipping Tool with a keyboard shortcut or the camera button. A local Win32 prototype has been built; it is not the MVP. A minimal GPUI window runs, but that does not establish whether GPUI is suitable for screen capture.

**Next step for the Developer (`h1-mvp`):** Test both capture methods on a single SDR monitor using the [experiment checklist](docs/decisions/0001-overlay.md#сборка-и-ручная-проверка). All 10 attempts must pass for each method, using the same build and configuration. Record the results and hand them over. Stop there: do not start work on the full toolbar until both methods meet the criterion.

## Install and run on Windows 11

### Download the EXE from GitHub

There is no MSI or Setup.exe installer yet. The [GitHub Actions workflow](.github/workflows/windows-exe.yml) builds a Windows x64 executable on every push. To get it without installing Rust or Visual Studio:

1. Sign in to GitHub and open **Actions → Build Windows EXE**. Select the run for your commit and wait for a green check. If the build fails, open the failed step's log.
2. Under **Artifacts** on the run summary page, download the `highlight-windows-x64-…` archive, extract it, and run `highlight.exe`. **Code → Download ZIP** downloads source code, not the executable.

**For repository owners:** To create the first build, enable GitHub Actions and push the sources, `Cargo.lock`, `LICENSE.md`, and the workflow file. The artifact is retained for up to 14 days. To build again, use **Run workflow** once the workflow is on the default branch. This is a test build, not a GitHub Release or proof that screen capture works on Windows 11.

### Build from source

1. Install [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/). Select **Desktop development with C++**, including the x64 MSVC tools and Windows SDK.
2. Install [Rust via rustup](https://rustup.rs/) with the `stable-x86_64-pc-windows-msvc` toolchain. You do not need DSH or GPUI to run the Win32 prototype.
3. Download or clone the source. Open PowerShell in the project root (the directory containing `Cargo.toml`), then build and launch the app:

   ```powershell
   cargo +stable-x86_64-pc-windows-msvc build --locked --release --bin highlight
   .\target\release\highlight.exe
   ```

Press `Ctrl+Alt+H` to enable annotation. Draw a line with the left mouse button or a rectangle with the right. Press `Ctrl+Alt+H` again to close the overlay.

## Development checks

Run these from the project root on Windows:

| Command | What it checks |
| --- | --- |
| `cargo test --locked --release --bin highlight` | Runs the Win32 prototype's unit tests, as in GitHub Actions. |
| `cargo clippy --locked --release --bin highlight -- -D warnings` | Runs static analysis and treats warnings as errors. |

Neither command checks the contents of a screenshot. For that, follow the [manual Windows 11 experiment](docs/decisions/0001-overlay.md#сборка-и-ручная-проверка).

## Documentation

- [Project rules and repository layout](AGENTS.md)
- [Product goals and scope](docs/product.md)
- [MVP proposal and acceptance criteria](openspec/changes/h1-mvp/proposal.md)
- [Updated mockup with the capture button](docs/design/mvp-preview.html) — illustrates the design, not the behavior of Windows.
