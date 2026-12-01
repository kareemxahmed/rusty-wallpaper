# Fixes applied (this pass)

Three real bugs from the previous ("cluad") pass have been fixed. The build
logs under `dev_artifacts/` (`task4_*.err`, `task4_relaunch.log`,
`build_task4.log`) document the failures; this file documents the fixes.

## 1. Every PNG/JPG thumbnail failed with `WIC decode HRESULT 0x80070057`

**Root cause** — `library.rs::cover_crop` had its branches swapped. For any
image wider than the 480×300 target (i.e. almost every wallpaper), it scaled
the width to `THUMB_WIDTH` but computed the *height* as
`THUMB_WIDTH * src_h / src_w` — which is *smaller* than `THUMB_HEIGHT`. The
WIC bitmap scaler then produced a buffer shorter than 300 rows, and the
centre crop asked `CopyPixels` for 300 rows from a ~240-row surface. WIC
rejects that with `E_INVALIDARG` (`0x80070057`).

**Fix** — `cover_crop` now scales so the scaler output is at least
`THUMB_WIDTH × THUMB_HEIGHT` on both axes (the actual *cover* semantics),
and `crop_rect` centre-crops the excess. Verified logically for landscape
(`source > target`), portrait (`source < target`) and square sources.

`library.rs` lines ~276–299.

## 2. Newly-added wallpapers never decoded a thumbnail

**Root cause** — `library::add_paths` hashed the canonical path with the
mask `& 0x7fff_ffff` (31 bits), but the inline hash in `main.rs`'s
`on_add_wallpaper` used `& 0x7fff_ffff_ffff_ffff` (63 bits). The same file
path therefore produced two different ids. After `add_paths` pushed the
item with the 31-bit id, the `main.rs` block recomputed the 63-bit id,
failed to find it in `state.items`, and returned `None` — so
`start_decodes` got an empty `new_items` list and no thumbnail thread ever
ran for the added file. The card sat on "preparing" forever.

**Fix** — `library::stable_id` and `library::canonical_path` are now `pub`
and the single source of truth. `add_paths` uses them; `main.rs`'s
`on_add_wallpaper` calls them instead of re-implementing the hash. The
mask mismatch is gone by construction.

`library.rs` lines ~130–155, ~164–199; `main.rs` lines ~297–312.

## 3. The GUI never actually set the desktop wallpaper

**Root cause** — `on_card_clicked` only wrote `active_id` into
`library.json`. There was no `SystemParametersInfoW` call anywhere, so
clicking a card did nothing to the desktop. The user's explicit request
("خليه يحط خلفيات فعليا") was unmet.

**Fix** — Added `library::set_desktop_wallpaper(item)` which:

- For **images** (PNG/JPG/WEBP) calls
  `SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(path), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE)`.
  This is the documented Win32 way to set the wallpaper and broadcast
  `WM_SETTINGCHANGE` so Explorer repaints immediately. Since Windows 8 the
  call accepts JPG/PNG/WEBP directly — no BMP conversion needed.
- For **videos** returns `VideoQueued`. The desktop video surface is owned
  by the engine (a separate process that hosts a child window on
  Progman/WorkerW — see design spec §11), not the GUI, so the GUI cannot
  and should not play it. The handler logs this honestly instead of
  silently doing nothing.
- For **missing** files returns `Missing`.
- If `SystemParametersInfoW` returns an HRESULT, returns `Failed`.

`on_card_clicked` looks the item up by id (holding the state lock only for
the lookup, so the Win32 call is outside the mutex), calls
`set_desktop_wallpaper`, and logs the outcome. `active_id` is still
recorded in `library.json` afterwards.

`library.rs` lines ~605–666; `main.rs` lines ~275–323.

## 4. Cleanup (warnings from `build_task4.log`)

- Removed unused imports: `HWND`, `IWICBitmapEncoder`,
  `IWICBitmapFrameEncode`, `IWICBitmapScaler`, `IWICFormatConverter`,
  `IWICStream`, `IMFAttributes`, `IMFMediaType`, `IMFSourceReader`,
  `IShellItem`, `IShellItemArray`.
- Added the imports the new wallpaper code needs: `SystemParametersInfoW`,
  `SPI_SETDESKWALLPAPER`, `SPIF_UPDATEINIFILE`, `SPIF_SENDCHANGE`,
  `SYSTEM_PARAMETERS_INFO_ACTION`, `SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS`.
- `#[allow(dead_code)]` on `WallpaperData.active` (used by
  `src/bin/snapshot.rs`) and on `SharedState` (reserved alias).
- The `MFShutdown` unused-`Result` warnings were already `let _ =` in the
  version shipped here.

## 5. Type fix (after first Windows build attempt)

The first Windows build reported `E0308`: `SystemParametersInfoW` in
windows 0.62.2 types `pvparam` as `Option<*mut c_void>`, not
`Option<*const c_void>`. Fixed the cast at `library.rs:656` to
`as *mut std::ffi::c_void`. The path buffer is read-only data; we never
write through the pointer, so the mutable cast is safe and only satisfies
the signature.

## 6. Discover: Steam + web search, GIF + URL wallpapers, video applies a frame

User report: "it doesn't support videos" + request to add a Steam-API game
search (fetch the game's artwork and add it as a wallpaper), a general
web image search, and the ability to add any MP4 and GIF wallpaper from a
URL.

### What changed

**New `network.rs`** — keyless online search + download, all over HTTPS via
`ureq` 3.1.2 (`rustls` + `ring`, no native deps, no OpenSSL/curl):
- `steam_search(query)` — hits `store.steampowered.com/api/storesearch`
  (the same keyless endpoint the store front uses). Returns game name + id,
  and resolves each to `cdn.akamaihd.net/steam/apps/<id>/library_background.jpg`
  (the wide 16:9 hero, ideal as a wallpaper), with `header.jpg` as a 404
  fallback resolved at download time.
- `web_image_search(query)` — keyless Wikimedia Commons `action=query`
  `generator=search` over the `File:` namespace, asking for a `thumburl` at
  the library thumbnail width + the canonical full-res `url`. CC-licensed,
  generous limits, no key.
- `download_result_to_file` / `download_url_to_file` — download to
  `%LOCALAPPDATA%\RustyWallpaper\discover\` and return the path; the caller
  feeds it through `library::add_paths` so it joins the library like any
  locally-added file. The slow network runs with **no `LibraryState` lock
  held** — only the brief `add_paths` (canonicalize + save) takes the lock.
- `decode_remote_thumb(url)` — fetch + decode a remote thumbnail to RGBA via
  `library::decode_image_thumb_bytes` so the Discover grid shows real
  artwork (Slint never touches a network URL directly).

**`library.rs`**:
- New `Gif` kind (`kind_of`): animated GIFs are decoded by WIC like any
  image; `SystemParametersInfoW` renders only the first frame, so they are
  honestly labeled "first frame" in the caption. The file dialog now
  accepts `*.gif` and the Library `Image` chip matches GIFs too.
- `video_thumb` refactored: extracted `read_video_sample(path, seek_ticks)`
  which returns the **full-resolution** decoded frame; the thumbnail path
  reuses it (cover-cropped), and a new `video_poster_png(item)` writes a
  full-res PNG of the first frame next to the video.
- `set_desktop_wallpaper` no longer silently no-ops on video (the reported
  "videos don't work"). It now extracts the poster frame via Media
  Foundation and applies **that** via `SystemParametersInfoW`, so the
  desktop visibly changes to a frame from the video. GIFs pass through
  directly (Windows renders the first frame). New `SetWallpaperResult`
  variants `AppliedPoster` / `AppliedGifFirstFrame` make the behaviour
  explicit. Full desktop animation still needs the engine (spec §11).
- `save_png` generalized to `save_rgba_png(width, height)` so the same
  encoder writes both the thumbnail cache and the full-res poster.
- New `discover_downloads_dir()` and `sanitize_filename()` helpers (used by
  `network.rs`), and `decode_image_thumb_bytes(bytes)` for in-memory image
  decode (used for remote thumbnails).

**`ui/models.slint`** — new `DiscoverResult` struct
(index / title / source / kind / thumb / added) for the Discover grid.

**`ui/screens/discover.slint`** (new) — the real Discover screen: a search
field with Steam / Web / All source chips, a URL-add row ("Paste any image
/ MP4 / GIF URL"), a status line, and a results grid where each card has an
Add button that flips to "Added" once the asset is in the library. Replaces
the old "coming later" placeholder.

**`ui/app.slint`** — wires the Discover screen (nav 1), adds the discover
properties (`discover-results`, `discover-query`, `discover-source`,
`discover-url`, `discover-status`, `discover-searching`) and six callbacks
(`discover-query-changed`, `discover-source-changed`, `discover-search`,
`discover-url-changed`, `discover-add-url`, `discover-add`).

**`main.rs`**:
- `mod network;` and a shared `DiscoverBacking` state (results + decoded
  thumbnails + the set of already-added indices).
- All discover work runs on background threads: search, thumbnail decode
  (one thread per result, fan-out), and download+add. Results update the
  UI via `slint::invoke_from_event_loop`. The download path holds no
  library lock during the network fetch.
- `card_clicked` now sets the active card immediately and applies the
  wallpaper on a background thread (a Video apply decodes an MF frame
  ~1s, which would freeze the UI on the main thread). New arms log
  `AppliedPoster` / `AppliedGifFirstFrame` honestly.
- The Library filter chip fix: GIFs now match the `Image` chip (previously
  a GIF would only show under `All`).

### Honest limitations (not animated by the GUI alone)

- Video wallpapers apply as a **still first-frame poster**, not an
  animated desktop. Windows has no single Win32 call to animate the
  desktop; that needs the engine (spec §11) parenting a child window to
  Progman/WorkerW. The poster makes the click non-dead: the desktop
  visibly changes.
- Animated GIFs render only their first frame on the desktop
  (`SystemParametersInfoW` limitation).
- Steam artwork resolution depends on what the publisher shipped
  (`library_background.jpg` is the best free, keyless asset; some apps
  only have `header.jpg`).
- Wikimedia Commons search is CC-licensed content; respect each file's
  license if you redistribute.

## Build / verify (on the Windows target)

```
cargo build --release -p rusty_gui
.\target\release\rusty_gui.exe                  # opens the GUI
.\target\release\rusty_gui.exe --add <image>    # add a wallpaper, watch the thumbnail decode
# click a card → desktop wallpaper changes; console prints
#   "wallpaper applied (image): <title> (<path>)"
#   "wallpaper applied (video first-frame poster): <title> (<path>)"
#   "wallpaper applied (gif, first frame only): <title> (<path>)"
```

### Discover usage

Click **Discover** in the sidebar:
- Pick a source chip — **Steam** (game-name search → game hero artwork),
  **Web** (Wikimedia Commons image search), or **All** (both merged).
- Type a query, press **Search**. Results stream in with real thumbnails.
- Click **Add** on any card to download the full-resolution asset into
  `%LOCALAPPDATA%\RustyWallpaper\discover\` and add it to the Library.
- Or paste a direct image / MP4 / GIF URL in the **URL** box and press
  **Add URL** to fetch and add it without searching.

### New dependency

`ureq = "=3.1.2"` with the `rustls` feature (HTTPS via rustls + ring, no
native OpenSSL/curl). Slint 1.19.0 and `windows` 0.62.2 stay pinned
exactly, as the spec requires.

