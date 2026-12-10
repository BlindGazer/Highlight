# Highlight

[Русский](README.md) | **English**

Highlight is a screen annotation tool for Windows 11. Draw over open windows, then open the built-in Snipping Tool with the keyboard or the camera button.

## Install and run on Windows 11

### Install the prepared package

Open the supplied [x64 installer](target/local-preview/package/Highlight-Setup-x64.exe) without elevation and select a writable folder. If Windows protects the folder, choose a different one rather than running as administrator. Launch `highlight.exe` in that folder. Settings live in its `settings` subfolder; you can select a separate folder for drafts. To uninstall, quit Highlight from the tray, then use Settings → Apps → Installed apps → Highlight. Uninstalling keeps your settings, drafts and unrelated files.

### Run the prepared build in your working copy

Exit any running instance of Highlight and open [Highlight for Windows x64](target/local-preview/current/highlight.exe). The path is permanent: after a new build is delivered, launch the same file. From PowerShell in the project root:

```powershell
.\target\local-preview\current\highlight.exe
```

Press `Ctrl+Win+Z` to enter or leave annotation mode. Select a tool and draw with the left mouse button; the right button draws a rectangle. Use `Tab` or `F6` to focus the toolbar.

### Download Highlight without building it

Open [Highlight releases](https://github.com/BlindGazer/Highlight/releases). Choose a stable release for regular use, or the **Pre-release** for the open PR you want to test. Under **Assets**, download one file:

- `highlight.exe` is portable. Place it in a writable folder and run it.
- `Highlight-Setup-x64.exe` is the Windows x64 installer. Run it without elevation.

No extraction or Rust installation is required. **Source code** is not the application. If no matching release has been published yet, use a local build. [Maintainer release procedure (Russian)](docs/releasing.md).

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

Neither command checks screenshot contents. See [Ф3 in the final Windows checks](docs/verification/h1-mvp-release.md#финальная-проверка-владельца--только-после-37) for the system capture criterion.

## Documentation

[Product scope](docs/product.md) · [Requirements and plans](openspec/changes/) · [Change history](CHANGELOG.md) · [Project rules](AGENTS.md) · [License](LICENSE.md)
