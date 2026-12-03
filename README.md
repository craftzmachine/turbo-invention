# PDF Compressor

A Windows desktop app for compressing one PDF at a time with Ghostscript. It saves a separate `_compressed.pdf` copy and offers Screen, Ebook, and Print presets.

## Development requirements

- Rust toolchain (Cargo)
- A complete Windows linker toolchain. For `x86_64-pc-windows-gnu`, install MinGW-w64 tools, including `dlltool.exe`, `as.exe`, and `windres.exe`, and add their `bin` folder to `PATH`. Alternatively, use the `x86_64-pc-windows-msvc` Rust target with Microsoft C++ Build Tools installed.
- Ghostscript for Windows to compress PDFs while developing. The app first checks for a bundled runtime, then `GHOSTSCRIPT`, `PATH`, and standard Program Files locations.

## Run during development

```powershell
cargo run
```

If Ghostscript is installed in a non-standard location, add its `bin` directory to `PATH` or set `GHOSTSCRIPT` to the full path of `gswin64c.exe`.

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
