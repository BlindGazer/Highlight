# Highlight

[Русский](README.md) | **English**

Highlight is a screen annotation tool for Windows 11. Draw over open windows, save a screenshot of the monitor with the camera button, or copy a region with `Win+Shift+S`.

## Install and run on Windows 11

### Install the prepared package

Open the supplied [x64 installer](target/local-preview/package/Highlight-Setup-x64.exe) without elevation and select a writable folder. If Windows protects the folder, choose a different one rather than running as administrator. Launch `highlight.exe` in that folder. Settings live in its `settings` subfolder; you can select a separate folder for drafts.

To uninstall, use Settings → Apps → Installed apps → Highlight or run the uninstaller in the installation folder. Highlight closes automatically after you confirm. If you have unsaved annotations, removal stops. Select a writable drafts folder in Settings, return to the drawing, press `Esc` and check that the draft was saved. Then retry the uninstall. Settings, drafts, screenshots and unrelated files are kept.

If you cancel, Highlight keeps running. If a file is in use or the app has restarted, close the program holding the file and retry the uninstall. Do not delete the installation folder manually.

### Run the prepared build in your working copy

Exit any running instance of Highlight and open [Highlight for Windows x64](target/local-preview/current/highlight.exe). The path is permanent: after a new build is delivered, launch the same file. From PowerShell in the project root:

```powershell
.\target\local-preview\current\highlight.exe
```

Press `Ctrl+Win+Z` to enter or leave annotation mode. Select a tool and draw with the left mouse button; the right button draws a rectangle. Use `Tab` or `F6` to focus the toolbar.

The camera on the toolbar or in the More menu captures the entire monitor you're annotating before the Windows save dialog opens. Choose where to save the lossless PNG at the original resolution. Saving or canceling leaves markup open, and the last successful save folder is remembered separately from drafts. To copy just a selected region to the clipboard, use `Win+Shift+S`.

If a drafts folder is selected, pressing `Esc` to exit with annotations saves the annotated screen as a new PNG. Older BMP drafts remain available without conversion. Clearing drafts leaves camera screenshots untouched, even in the same folder.

### Download Highlight without building it

For regular use, choose a stable [Highlight release](https://github.com/BlindGazer/Highlight/releases). Under **Assets**, download the installer `Highlight-Setup-x64.exe` or the portable app `highlight.exe`. These are ready-to-run EXEs. No extraction is needed. **Source code** is not the application.

To test a branch, sign in to GitHub and open **Conversation** on a PR created with the [owner's command](docs/releasing.md#подготовка-pr). In the description next to the commit SHA, choose one ZIP: **Установщик** (installer) or **Portable**. The archive name includes the version, run and attempt. Extract the single EXE: run `Highlight-Setup-<version>-x64.exe` without elevation or place `Highlight-Portable-<version>-x64.exe` in a writable folder. You don't need the manifest. This is a test build, not a release.

The description links to the original commit's artifacts until they expire. If the PR has newer commits, open the **Highlight / Кандидат PR** summary for the latest commit and check its PR number and SHA before downloading.

If **Highlight / Предрелиз** is available, check the PR number and SHA in the **Pre-release** description. Its **Assets** offer the same two versioned EXEs without ZIPs. A different SHA does not confirm the current commit. [Maintainer release procedure (Russian)](docs/releasing.md).

### Build from source

1. Install [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with **Desktop development with C++**, x64 MSVC tools and the Windows SDK.
2. Install [Rust via rustup](https://rustup.rs/) with the `stable-x86_64-pc-windows-msvc` toolchain.
3. From the project root, run:

   ```powershell
   cargo +stable-x86_64-pc-windows-msvc build --locked --release --bin highlight
   .\target\release\highlight.exe
   ```

## Development checks

```powershell
cargo test --locked --release --bin highlight --no-run
cargo clippy --locked --release --bin highlight -- -D warnings
```

`--no-run` only builds the tests. For the migration, use the [current task queue and verification criteria](openspec/changes/h1-mvp/tasks.md#очередь-исполнения-одна-активная-задача). Do not run the full GUI suite on the user's desktop. Historical Win32 probes do not verify GPUI rendering; before an isolated run, check the tool and all its file outputs against the [file placement rules](docs/architecture.md#правило-размещения-файлов).

Neither command checks screenshot contents. See [Ф3 in the final Windows checks](openspec/changes/h1-mvp/tasks.md#финальная-проверка-владельца) for the system capture criterion.

## Documentation

[Documentation index](docs/README.md) · [Design and mockups](docs/design/README.md) · [Product scope](docs/product.md) · [Requirements and plans](openspec/changes/) · [Change history](CHANGELOG.md) · [Project rules](AGENTS.md) · [License](LICENSE.md)
