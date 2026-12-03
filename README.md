# PDF Compressor

A Windows desktop app for compressing one PDF at a time with Ghostscript and Iced. It saves a separate compressed copy and offers Screen, Ebook, and Print presets. The app uses a dark interface with drag and drop, a live indeterminate progress bar, elapsed time, cancellation, destination-folder selection, and before/after size reporting.

## Features

- Choose a PDF with the file picker or drag it into the app.
- Select Screen, Ebook (default), or Print compression.
- Save beside the source PDF by default, or select another existing destination folder.
- Keep existing files safe: if the proposed output name is taken, the app creates a numbered name such as `document_compressed_2.pdf`.
- Cancel a running compression. Ghostscript is stopped and its temporary output is removed; the source PDF remains available for retry.
- Open the compressed PDF or its containing folder after completion.
- Ghostscript runs as a background process without opening a console window.

## Code layout

- `src/main.rs` — app startup, window icon, and Windows no-console setting.
- `src/app.rs` — application state, messages, event subscriptions, and workflow.
- `src/ui.rs` — Iced layout and styling.
- `src/compression.rs` — Ghostscript discovery and cancellable process execution.
- `src/files.rs` — PDF validation, safe output naming, file size formatting, and open actions.

## Development requirements

- Rust toolchain (Cargo)
- A complete Windows linker toolchain. For `x86_64-pc-windows-gnu`, install MinGW-w64 tools, including `dlltool.exe`, `as.exe`, and `windres.exe`, and add their `bin` folder to `PATH`. Alternatively, use the `x86_64-pc-windows-msvc` Rust target with Microsoft C++ Build Tools installed.
- Ghostscript for Windows to compress PDFs while developing. The app first checks for a bundled runtime, then `GHOSTSCRIPT`, `PATH`, and standard Program Files locations.

## Run during development

```powershell
cargo run
```

If Ghostscript is installed in a non-standard location, add its `bin` directory to `PATH` or set `GHOSTSCRIPT` to the full path of `gswin64c.exe`.

Run formatting, compilation, and unit checks with:

```powershell
cargo fmt -- --check
cargo check
cargo test
```

## Create a portable app folder

Build the 64-bit release executable, then pass the root folder of a 64-bit Ghostscript installation. The script copies the executable, icon, and Ghostscript installation files into a portable folder. The Ghostscript license and documentation files are retained.

```powershell
cargo build --release
.\scripts\package-windows.ps1 -GhostscriptRoot "C:\Program Files\gs\gs10.08.0"
```

The output is `dist\PDF Compressor`. Zip that folder to share it. The app looks for `ghostscript\bin\gswin64c.exe` beside the executable and sets Ghostscript's resource search path from the bundled `lib`, `Resource`, and `fonts` folders.

The app window uses `assets\pdf-compressor.png` as its design source. The Windows executable icon is embedded when `windres.exe` (GNU target) or `rc.exe` (MSVC target) is available during the build. A copy of the `.ico` is also included in the portable folder.

## Ghostscript licensing

The packaging script copies the Ghostscript files you provide; it does not download Ghostscript. Before sharing the portable folder, check that your use and redistribution comply with the license for that Ghostscript build. Artifex offers Ghostscript under AGPL terms or a commercial license and says to review the AGPL carefully for distribution cases: [Artifex Ghostscript FAQ](https://www.ghostscript.com/faq/index.html).
