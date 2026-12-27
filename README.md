# Luma · Lightweight Live Wallpaper Engine for Windows 11

**[Download for Windows x64](https://github.com/Kite1219/Luma/releases/latest/download/Luma-win-x64.zip)**  ·  [Watch the 8-second Moonrise loop](https://github.com/Kite1219/Luma/releases/download/v3.0.0/Moonrise.mp4)  ·  [Report an issue](https://github.com/Kite1219/Luma/issues)

I wanted the desktop to move when I could see it and stop doing work when I opened a game. Luma plays a local video or GIF behind your desktop icons. Cover the desktop with a maximized window and the player stops drawing frames. Close the Workshop and the entire browsing process exits.

On my Windows 11 laptop, the Rust player peaked at **3.62 MiB of private resident RAM** during a short playback test. Its total working set peaked at **18.84 MiB**, including shared pages. [See the measurements](#what-it-used).

![Workshop with trending videos, resolution and tag filters, creator names, votes and download buttons](docs/workshop.png)

## Try it in a minute

1. Extract the release ZIP to a writable folder. Run **Luma.exe** and press **Win+D** to see Moonrise. This personal build is unsigned.
2. Right-click the moon in the system tray and choose **Choose GIF or video**. Or find a video in the Workshop, download it and click **Use wallpaper**.
3. Close the Workshop. Open Luma again to browse, or choose **Exit Luma** from the tray to restore your normal background.

For offline playback of the bundled loop, launch `Luma.exe --tray`. Toggle **Start with Windows** directly from Luma's system tray menu (the public ZIP makes no startup changes until you enable it).

## Pick the right loop

Search the live Steam Workshop by topic, filter by resolution and content rating, or sort the current page by favorites, views, votes, subscriptions or size. Press **Ctrl+K** to focus search, or paste a Workshop link into **Library** (where you can also multi-select and bulk-delete wallpapers). The **Steam** button opens the original listing.

![Local video library with one-click playback and folder controls](docs/library.png)

**Default** imports the first 15 seconds at 24 fps. **Smooth** targets 30 fps. **Eco** halves both dimensions and targets 15 fps. The tray lets you choose up to 60 seconds, slow playback or save power on battery. Imports center-crop to the primary display, strip audio and use lossy JPEG compression.

![The actual tray menu and import settings over the Moonrise sample](docs/controls.png)

## What it used

![Memory and CPU measurements during playback and while covered](docs/memory.png)

[Raw player results](docs/playback.txt) · [Workshop snapshot](docs/browse.txt) · [Measurement script](tools/bench.py)

One Windows 11 laptop, one personal loop, Workshop closed. The 12.15-second playback sample averaged 23.2 fps and 3.11% of total CPU. It read 115 MB and wrote zero bytes. The following 4.05-second covered sample recorded zero frames and 0.00% CPU. A separate snapshot with the Workshop open showed 9.34 MiB of combined private resident memory.

This measures the original v3 player before packaging changes. It excludes GPU memory, file-system cache and temporary import or download processes. Results depend on your media, hardware and power settings. There was no head-to-head test against Wallpaper Engine.

To repeat the test, install Python and psutil. Start with automatic pause enabled, close the Workshop and maximize your terminal. Run `python tools/bench.py 2 c5 12 c5 4` from the source folder. It samples every 200 ms and toggles automatic pause off and back on. Check that pause is enabled again if you interrupt it.

## Before you download

- Luma targets the primary monitor on Windows 11. Explorer updates can affect desktop integration. It plays videos and GIFs. Wallpaper Engine scene, web and application projects require their own runtimes.
- Opening Workshop installs [SteamCMD](https://developer.valvesoftware.com/wiki/SteamCMD) locally if missing. Sign in through Luma's built-in Steam dialog (forwards credentials locally to SteamCMD with no visible console window) and use **Sign out** anytime to clear saved sessions while keeping your wallpapers. Access depends on your account and may require ownership.
- The first media import uses Windows PowerShell to fetch [imageio-ffmpeg for Windows](https://pypi.org/project/imageio-ffmpeg/0.8.2/) and checks the package and binary SHA-256 hashes. You can supply a compatible FFmpeg executable at `tools/ffmpeg.exe` instead.
- The active personal loop is capped at 256 MiB. A replacement can temporarily use another 256 MiB. Downloaded originals and SteamCMD data are separate. Keep the working folder private after login because it can contain Steam session data.

## Build from source

Use stable Rust for x86_64-pc-windows-gnu with MinGW and windres on PATH. Run in PowerShell from the repo root.

```powershell
$env:RUSTFLAGS = '-C link-self-contained=yes'
cargo test --release --locked
cargo test --release --locked --manifest-path workshop/Cargo.toml
cargo build --release --locked
cargo build --release --locked --manifest-path workshop/Cargo.toml
Copy-Item target/release/Luma.exe .
Copy-Item workshop/target/release/LumaWorkshop.exe tools/
```

The player decodes a strip at a time. The Workshop runs in a separate native Win32 process. The included Moonrise sample was generated with [scene.py](tools/scene.py) and [pack_scene.py](tools/pack_scene.py).

Luma is independent of Valve and Wallpaper Engine. Workshop artwork belongs to its respective creators. The release includes only the original Moonrise wallpaper.

**If Luma earns a spot in your tray, star the repo.** To help improve performance, share your display resolution, playback mode and measurements in an issue.
