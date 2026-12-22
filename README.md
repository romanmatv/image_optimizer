<p align="center">
  <img src="logo.png" alt="Image Optimizer logo" width="240">
</p>

<h1 align="center">Image Optimizer</h1>

<p align="center">
  A native Windows image compressor that picks the quality for each file by how visible the difference is.
</p>

## Features

- Reads **PNG, JPG, WebP, GIF, BMP, HEIC and HEIF**; writes **PNG, JPG or WebP**.
- Automatic quality with three levels (Maximum, Optimal, Strong) or a manual value from 1 to 100.
- Batch processing of files and folders, added by drag and drop, dialogs or command-line arguments.
- Before/after preview with a split divider and zoom.
- Saves next to the original (`_min` suffix by default), into one folder, or into a folder that keeps the
  directory structure. Original files are never overwritten.
- Animated GIF and WebP can be converted to animated WebP; APNG saved as PNG is recompressed losslessly.
- Converts embedded color profiles to sRGB and applies EXIF rotation. EXIF is removed unless you choose to keep it.
- Adjustable number of threads; light, dark and system themes.

## How it works

An encoder does not know whether its artifacts can be seen: the same `q80` is wasteful for a blurred
background and too low for text. So the quality is searched for separately for every file.

1. **Decode** the image to 8-bit sRGB RGBA.
2. **Sample** it. Images up to 1.6 megapixels are checked whole. Larger ones are represented by up to
   eight 448×448 tiles taken at 100% scale, ranging from the smoothest areas to the most detailed.
3. **Search** with a binary search for the lowest quality whose
   [SSIMULACRA2](https://github.com/cloudinary/ssimulacra2) score still reaches the target. The score is
   the average of the mean and the worst tile, so a local defect is not hidden by the rest of the picture.

   | Level   | Target score | Meaning                                |
   | ------- | -----------: | -------------------------------------- |
   | Maximum |           90 | No differences even when zoomed in     |
   | Optimal |           82 | No visible differences at 100% zoom    |
   | Strong  |           70 | Slight differences are visible up close |

4. **Encode** the full image:
   - **JPG:** [MozJPEG](https://github.com/mozilla/mozjpeg), progressive; both 4:2:0 and 4:4:4 are tried and the smaller one wins.
   - **WebP:** [libwebp](https://chromium.googlesource.com/webm/libwebp); lossy or lossless, whichever is smaller.
   - **PNG:** the smallest palette that passes ([imagequant](https://github.com/ImageOptim/libimagequant)),
     otherwise lossless; then [oxipng](https://github.com/shssoichiro/oxipng). The palette threshold is
     6 points lower, because the metric penalizes dithering more than the eye does.
5. **Keep the original** if the output format is the same and recompression gains too little (less than
   about 3% for lossy results).

## Interface languages

<p align="center">
  <img src="screen.png" alt="Image Optimizer ui">
</p>

English, Русский, Deutsch, Français, Italiano, Español, Polski, 日本語, 한국어.

The language follows the Windows display language, with English as the fallback. It can be changed with a
button in the window title bar. Translations live in [`src/i18n`](src/i18n).

## System requirements

- Windows 11 (build 22000 or later), x64.
- [Windows App Runtime](https://learn.microsoft.com/windows/apps/windows-app-sdk/downloads) 2.6.4 or newer.
  If it is missing, the application offers to open the download page.

## Build and run

You need:

- [Rust](https://rustup.rs) 1.95 or newer with the MSVC toolchain;
- [Visual Studio Build Tools](https://visualstudio.microsoft.com/downloads/) with the
  "Desktop development with C++" workload (the codecs are compiled from C sources);
- Windows App Runtime (see above).

Run from the repository root:

```powershell
cargo run --release
```

To build only:

```powershell
cargo build --release
```

The executable is written to `target\release\image_optimizer.exe`. Files and folders can be passed as arguments:

```powershell
.\target\release\image_optimizer.exe photo.heic C:\Pictures
```

### Tests

```powershell
cargo test
```

### Benchmark without the UI

The first argument is the output format (`png`, `jpg` or `webp`), followed by the files:

```powershell
cargo run --release --example measure -- jpg photo1.jpg photo2.heic
```

In debug builds the interface language can be overridden with the `IMAGE_OPTIMIZER_LANG` environment
variable (`en`, `ru`, `de`, `fr`, `it`, `es`, `pl`, `ja`, `ko`).

## License

[GNU GPL v3](LICENSE). The PNG palette is built with `imagequant`, which is available under GPL-3.0-or-later
or a commercial license.
