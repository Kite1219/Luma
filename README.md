# Luma · Lightweight animated wallpapers for Windows 11

Play a video or GIF behind your desktop icons. Find animated wallpapers on Steam Workshop, or bring your own. Luma is a free, open-source wallpaper engine written in Rust for Windows 11 x64.

**[Download Luma for Windows](https://github.com/Kite1219/Luma/releases/latest/download/Luma-win-x64.zip)** · [Release notes](https://github.com/Kite1219/Luma/releases/latest) · [Report an issue](https://github.com/Kite1219/Luma/issues)

**3.88 MiB of private resident RAM** in a [15-second playback test](#memory-and-performance). Total working set peaked at 23.24 MiB including shared pages. Close the Workshop and its entire process exits. Only the tray player stays running, and it pauses drawing when a game or maximized window covers the desktop.

![Luma Workshop showing landscape wallpapers with resolution, ratings, download sizes and page controls](docs/gallery.png)

## Get started

**No Steam sign-in is needed** to play local videos or GIFs, browse public listings, or preview public artwork. [Why does Luma ask me to sign in for downloads?](#why-does-luma-ask-me-to-sign-in-for-downloads)

1. Download the ZIP and extract the **whole Luma folder** somewhere writable. Run **Luma.exe**. The included Moonrise loop works offline. This build is unsigned.
2. **Use your own file** by right-clicking the moon in the Windows tray and choosing **Choose GIF or video**. Or open **Workshop and library…**, find a video, choose **Download**, then **Apply**.
3. Close the Workshop to release its memory. Press **Win+D** to see your wallpaper. Use the tray menu to pause, change import options, enable **Start with Windows**, or exit.

**Updating an existing installation?** Exit Luma from the tray and close Workshop first. Copy the three files from the extracted folder into the same locations in your existing installation. Keep your wallpapers, settings and SteamCMD folder.

## Find a wallpaper

| Action | How |
| --- | --- |
| Search or open a Steam link | Press **Ctrl+K**, type or paste, then press **Enter**. |
| Jump to a page | Click the number between **Prev** and **Next**, or press **Ctrl+G**. Enter a page and press **Enter** or click **Go**. **Esc** cancels the edit. |
| Narrow your results | Filter by type, resolution, tag and content rating. Sort the current page by popularity or file size. |
| Preview before downloading | Click the artwork. Animated GIF previews play in a separate window. A still image stays still. **Esc** closes the window. |
| Play a saved video | Select it in **Library**, click the preview for muted playback, or choose **Apply wallpaper**. |

![Luma Library showing a downloaded video, preview, Apply wallpaper and folder controls](docs/collection.png)

**Format support.** Luma plays video and GIF loops on the primary monitor. Wallpaper Engine scene, web and application projects need their own runtimes. Steam artwork is a creator-supplied preview and may differ from the downloaded video. Local video previews depend on Windows codec support.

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

- **Quality.** The default import prepares the first 15 seconds at 24 fps. Smooth targets 30 fps. Eco uses half resolution at 15 fps. Choose 15, 30 or 60 seconds from **Import options**. Imports center-crop to your display, remove audio and use lossy JPEG compression.
- **Storage.** The prepared personal loop is capped at 256 MiB. Replacing it can temporarily require another 256 MiB. Downloaded originals, SteamCMD and FFmpeg take additional space. Playback reuses the prepared loop.
- **FFmpeg.** The first personal import uses PowerShell to fetch FFmpeg and verify the package and executable hashes. You can also supply a compatible executable at `tools/ffmpeg.exe`.

## Build from source

Use stable Rust for `x86_64-pc-windows-gnu` with MinGW and `windres` on PATH. From the repository root in PowerShell, run

```powershell
cargo test --locked
cargo test --locked --manifest-path workshop/Cargo.toml
cargo build --release --locked
cargo build --release --locked --manifest-path workshop/Cargo.toml
Copy-Item target/release/Luma.exe .
Copy-Item workshop/target/release/LumaWorkshop.exe tools/
```

Luma is independent of Valve and Wallpaper Engine. Workshop artwork belongs to its creators. The release includes only the original [Moonrise](tools/scene.py) wallpaper.
