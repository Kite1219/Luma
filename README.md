# Luma · Lightweight animated wallpapers for Windows 11

Play a video, GIF, or experimental Scene or Web wallpaper behind your desktop icons. Find animated wallpapers on Steam Workshop, or bring your own. Luma is a free, open-source wallpaper engine written in Rust for Windows 11 x64.

**[Download Luma for Windows](https://github.com/Kite1219/Luma/releases/latest/download/Luma-win-x64.zip)** · [Release notes](https://github.com/Kite1219/Luma/releases/latest) · [Report an issue](https://github.com/Kite1219/Luma/issues)

**3.88 MiB of private resident RAM** in a [15-second playback test](#memory-and-performance). Total working set peaked at 23.24 MiB including shared pages. Close the Workshop and its entire process exits. Only the tray player stays running, and by default it pauses drawing when a game or maximized window covers the desktop. Turn off **Pause when desktop is covered** in the tray to keep playing. Luma remembers this setting after a restart.

![Luma Workshop showing landscape wallpapers with resolution, ratings, download sizes and page controls](docs/gallery.png)

## Get started

**No Steam sign-in is needed** to play local videos or GIFs, browse public listings, or preview public artwork. [Why does Luma ask me to sign in for downloads?](#why-does-luma-ask-me-to-sign-in-for-downloads)

1. Download the ZIP and extract the **whole Luma folder** somewhere writable. Run **Luma.exe**. The included Moonrise loop works offline. This build is unsigned.
2. **Use your own file** by right-clicking the moon in the Windows tray and choosing **Choose GIF or video**. Or open **Workshop and library…**, find a video, choose **Download**, then **Apply**.
3. Close the Workshop to release its memory. Press **Win+D** to see your wallpaper. Use the tray menu to pause, change import options, enable **Start with Windows**, or exit.

**Updating an existing installation?** Exit Luma from the tray and close Workshop first. Copy the files from the extracted folder into the same locations in your existing installation, including **tools/LumaRender.exe** and **tools/WebView2Loader.dll**, which are required for Scene and Web wallpapers. Keep your wallpapers, settings and SteamCMD folder.

## Find a wallpaper

| Action | How |
| --- | --- |
| Search or open a Steam link | Press **Ctrl+K**, type or paste, then press **Enter**. |
| Jump to a page | Click the number between **Prev** and **Next**, or press **Ctrl+G**. Enter a page and press **Enter** or click **Go**. **Esc** cancels the edit. |
| Narrow your results | Filter by type, resolution, tag and content rating. Sort the current page by popularity or file size. |
| Preview before downloading | Click the artwork. Animated GIF previews play in a separate window. A still image stays still. **Esc** closes the window. |
| Play a saved video | Select it in **Library**, click the preview for muted playback, or choose **Apply wallpaper**. |

![Luma Library showing a downloaded video, preview, Apply wallpaper and folder controls](docs/collection.png)

**Format support.** Luma plays video, GIF and image loops on the primary monitor, and can experimentally convert Scene and Web wallpapers. Application wallpapers are not supported for playback. Steam artwork is a creator-supplied preview and may differ from the downloaded wallpaper. Local video previews depend on Windows codec support.

**Local files.** Put your own videos, GIFs or images in the **wallpapers** folder and refresh **Library**. Loose files and folders without Wallpaper Engine metadata appear alongside Workshop downloads. Deleting a loose file removes only that file.

## Scene and Web wallpapers (experimental)

Download a Scene or Web wallpaper from Workshop and choose **Apply**. The included **tools/LumaRender.exe** converts it into a silent loop before playback. The renderer and its browser processes close when conversion finishes, and the temporary Web browser profile is removed after normal completion or an error.

- **Scene:** Supports many 2D scenes, including layered images, puppet animations, particles, text and custom shaders. Requires OpenGL 3.3 or later during conversion.
- **Web:** Supports self-contained local HTML, CSS and JavaScript wallpapers. Requires the Microsoft Edge WebView2 Runtime, which is included with Windows 11. Web rendering is limited to the wallpaper's own local files; external websites and CDNs are blocked.

These loops do **not** respond to the mouse or live audio, and clocks show the time captured during conversion. Some scenes omit unsupported layers or effects, especially when they need Wallpaper Engine's shared assets. Embedded video textures inside Scene packages, 3D perspective scenes, and scenes exceeding the 1 GiB GPU texture limit are unsupported.

## Audio and display fitting

- **Audio:** Videos are muted by default. To hear a video's sound, enable **Wallpaper audio** from the tray menu. The tray identifies silent tracks and missing audio. Half speed mutes sound. Audio stops when playback pauses, Windows locks, the screen turns off, or you switch wallpapers or exit. Reimport videos that were prepared with an earlier version to make their audio available.
- **Fill (default):** Scales the wallpaper to cover the primary monitor and crops the edges.
- **Fit:** Enable **Fit to screen and preserve next import** under the tray menu's **Import options** to show the entire image with black bars where needed. Uncheck it to return to Fill.
- Both modes preserve the aspect ratio on portrait, landscape and ultrawide displays, adapt when the display changes, and remember your choice. Reimport an existing wallpaper after switching modes for the best result.

## Memory and performance

Luma keeps browsing and playback in separate Windows processes. The player decodes the loop in strips, and the gallery only loads thumbnails around the visible rows. **Pause when desktop is covered** is enabled by default.

| Player measurement | Result |
| --- | ---: |
| Peak private resident memory (RAM unique to Luma) | **3.88 MiB** |
| Peak total working set (includes shared pages) | 23.24 MiB |
| Peak private committed memory | 4.72 MiB |
| Average playback rate | 23.68 fps |
| Average share of total CPU | 2.43% |
| Disk reads / writes | 34.33 MB / 0 bytes |

[Raw sample](docs/playback.txt) · [Measurement script](tools/bench.py)

One 15.08-second sample on a Windows 11 laptop playing a personal loop with Workshop closed. The running player used the same playback code as v3.2.0. Samples were taken every 200 ms. Results vary with media, resolution, hardware and power settings. These figures exclude GPU memory, filesystem cache and separate browsing, import and download processes. Opening Workshop or playing a video preview uses additional memory. No competing product was benchmarked.

A later sample of the player before the v3.3.0 release, running as **Luma.exe --tray**, used **3.14 MiB private memory** and **13.25 MiB working set**. Converting Scene and Web wallpapers temporarily uses additional memory, often several hundred MiB.

To repeat the measurement, install Python and psutil, close Workshop, leave the wallpaper visible and run `python tools/bench.py 15` in a small terminal from the repository root. A covered desktop may pause playback.

## Why does Luma ask me to sign in for downloads?

A public Workshop listing shows the creator’s description and preview. Getting the actual wallpaper files is a separate request. Luma uses [SteamCMD](https://developer.valvesoftware.com/wiki/SteamCMD), Valve’s command-line client, to make that request with your Steam account. Steam decides which files you can download and may require you to own Wallpaper Engine. Opening Workshop sets up SteamCMD in the Luma folder. It has its own session, so you may see a prompt even if the Steam desktop app is already signed in.

### What happens when you sign in

1. **You choose Download or Sign in.** If a saved session is available, Luma can reuse it for downloads. Otherwise, Luma opens its own sign-in dialog.
2. **Luma handles your input locally.** The dialog belongs to Luma. It reads your account name, password and any Steam Guard code you enter, then passes them to SteamCMD on your PC. SteamCMD communicates with Steam. Luma has no sign-in server.
3. **Steam confirms access.** You may need to approve the request in the Steam mobile app. Only approve a sign-in you initiated and recognize. See [Steam’s account security recommendations](https://help.steampowered.com/en/faqs/view/6639-EB3C-EC79-FF60).

### What stays on your PC

Luma passes your account name on the SteamCMD command line. Your password and Guard code go through a local input pipe. Luma clears the input field and its temporary credential buffers after submission and does not write those secrets to its settings or download log. Your account name can appear in the log.

SteamCMD can save a reusable session under `tools/steamcmd/`. **Keep that folder private.** To share Luma, send the [clean release ZIP](https://github.com/Kite1219/Luma/releases/latest/download/Luma-win-x64.zip). On a shared PC, choose **Sign out** in Luma to clear all Steam logins saved by Luma’s SteamCMD. Your downloaded wallpapers and Steam desktop session stay in place.

### How to verify it yourself

The [sign-in dialog](workshop/src/ui.rs), [SteamCMD input handling](workshop/src/signin.rs) and [download and sign-out code](workshop/src/steamcmd.rs) are public. Anyone can inspect the source. The release is unsigned, so reading the code alone cannot prove which code a downloaded executable runs. You can [build Luma from source](#build-from-source) or skip sign-in entirely and use local files.

## Imports and storage

- **Quality.** The default import prepares the first 15 seconds at 24 fps. Smooth targets 30 fps. Eco uses half resolution at 15 fps. Choose 15, 30 or 60 seconds from **Import options**. Imports use your Fill or Fit setting and lossy JPEG compression.
- **Formats.** The file picker accepts GIF, animated WebP, PNG, JPEG, BMP, MP4, M4V, MOV, MKV, WebM, AVI, WMV, FLV, TS, M2TS, MPG, MPEG and OGV. Codec support varies.
- **Errors.** If an import fails, Luma and Workshop show the reason reported by the renderer or FFmpeg, such as a missing asset, an unsupported feature or a file that is too large. Your previous wallpaper remains unchanged.
- **Storage.** The prepared personal loop is capped at 256 MiB. Replacing it can temporarily require another 256 MiB. Downloaded originals, SteamCMD and FFmpeg take additional space. Playback reuses the prepared loop.
- **FFmpeg.** The first personal import uses PowerShell to fetch FFmpeg and verify the package and executable hashes. You can also supply a compatible executable at `tools/ffmpeg.exe`.

## Build from source

Use stable Rust for `x86_64-pc-windows-gnu` with MinGW and `windres` on PATH. From the repository root in PowerShell, run

```powershell
$env:RUSTUP_TOOLCHAIN="stable-x86_64-pc-windows-gnu"
$env:RUSTFLAGS="-C link-self-contained=yes"
cargo test --release --locked
cargo test --release --locked --manifest-path workshop/Cargo.toml
cargo test --release --locked --manifest-path renderer/Cargo.toml
cargo build --release --locked
cargo build --release --locked --manifest-path workshop/Cargo.toml
cargo build --release --locked --manifest-path renderer/Cargo.toml
Copy-Item target/release/Luma.exe .
Copy-Item workshop/target/release/LumaWorkshop.exe tools/
Copy-Item renderer/target/release/LumaRender.exe tools/
```

Luma is independent of Valve and Wallpaper Engine. Workshop artwork belongs to its creators. The release includes only the original [Moonrise](tools/scene.py) wallpaper.

When building for the GNU toolchain, copy the x64 **WebView2Loader.dll** from the **webview2-com-sys** dependency (under **renderer/target/release/build/webview2-com-sys/**) into **tools/**, next to **LumaRender.exe**.

The Scene renderer includes a modified copy of [apolline-scene](https://github.com/Pisosenie/apolline-scene) 0.2.0 by Danil Zorin, available under MIT or Apache-2.0. See [its license files](renderer/vendor/apolline-scene/LICENSE-MIT).
