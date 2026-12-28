<p align="center">
  <img src="build/app-icon-v2.png" width="112" alt="HF Access Desk icon" />
</p>

# HF Access Desk

HF Access Desk is a Tauri desktop app with a Rust backend and a Rust WebAssembly interface for reviewing gated Hugging Face dataset requests on Windows and macOS. It brings the pending, accepted, and rejected queues from your personal and writable organization repositories into one workspace.

![Access requests with fictional demo data](docs/screenshots/dashboard.png)

## Review requests

- Search by requester, email, or dataset. Filter by status and date, sort results, and keep bulk selections across pages.
- Approve, reject, revoke, reset, or return requests to pending. Add an optional reason when rejecting or resetting.
- Open a request to read its submitted answers, requests across datasets, and local decision history.
- Export the filtered queue as CSV. Export the encrypted local decision log as CSV or JSON.
- Use **Ctrl+K** to search and **Ctrl+B** to collapse or expand the sidebar, or **⌘K** and **⌘B** on a Mac. Choose Dark, Light, or follow the system appearance in Settings.

| Request details | Audit log |
| --- | --- |
| ![Request details with fictional data](docs/screenshots/request-details.png) | ![Audit log with fictional data](docs/screenshots/audit-log.png) |

## Dataset analytics

Analytics covers open and gated datasets, including repositories without access requests. Compare rolling 30-day downloads, all-time downloads, likes, storage, access, and repository dates. Totals include coverage counts for fields that may be missing. [Hugging Face download counting](https://huggingface.co/docs/hub/datasets-download-stats)

![Dataset analytics with fictional demo data](docs/screenshots/dataset-analytics.png)

Local observations capture the current counters once per UTC day. They are encrypted, separated by account, and retained for up to 730 days and 100,000 observations. After analytics is opened, automatic request refresh also checks for fresh metadata. The analytics screen caches metadata for 15 minutes. Its Refresh button fetches new metadata immediately.

To chart actual daily downloads, import a Hugging Face Publisher Analytics CSV with the `repoType`, `repoName`, `timestamp`, and `downloads` columns. Imports support up to 100,000 rows and 20 MB per file. The chart shows dates for which every selected dataset reports a value. [Hugging Face Publisher Analytics](https://huggingface.co/docs/hub/publisher-analytics)

## Install or upgrade

Download the Windows x64 `HF-Access-Desk-Setup-<version>.exe` from the release assets, or build it from source below. The installer supports both current-user and all-users installations. It reuses the existing installation folder when upgrading in the same mode. [GitHub Releases](https://github.com/samanjoy2/hf-manual/releases/latest)

On first launch, enter a Hugging Face user access token with permission to review the relevant gated datasets. Decisions require write access. Upgrades on the same Windows account can read the encrypted token, audit log, notification baseline, and analytics data saved by earlier versions. Appearance and refresh settings carry over. Set the sidebar preference again if you had saved it in the older interface. [Hugging Face token settings](https://huggingface.co/settings/tokens) · [Gated dataset permissions](https://huggingface.co/docs/hub/datasets-gated)

Request monitoring runs while the app is open and refreshes every five minutes by default. The first complete refresh establishes a baseline. Later Windows notifications contain only the number of new pending requests. Installed builds can also notify you about available stable releases. The app verifies the installer against the release SHA-256 checksum before saving it and again before opening it. Installation starts when you select **Install and restart**.

### macOS

The macOS version needs macOS 13 or newer and runs on Apple silicon and Intel Macs. Open the `HF-Access-Desk-<version>-macOS.dmg` file and drag HF Access Desk to Applications. Builds without an Apple Developer ID are blocked on first launch. To allow one, open **System Settings → Privacy & Security** and choose **Open Anyway**. macOS may also ask for Keychain access again after an update to such a build. Updates download in the app, and you drag the new version to Applications.

## Build from source

Use Windows 10 or newer, the Rust 1.95+ x64 MSVC toolchain, and Visual Studio Build Tools with **Desktop development with C++**. The app uses the shared Microsoft Edge WebView2 Runtime. Building a Windows installer also requires NSIS.

```powershell
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
powershell -ExecutionPolicy Bypass -File scripts/build-renderer.ps1
cargo run --locked
cargo test --locked
cargo run --locked -- --demo
powershell -ExecutionPolicy Bypass -File scripts/package-windows.ps1
```

The packaging script writes the installer and its SHA-256 file to `dist/`. Pass `-Makensis` with the full path to `makensis.exe` if NSIS is installed outside its default location.

On a Mac, install the Xcode command line tools and the same `wasm-bindgen-cli` version, then run:

```bash
rustup target add wasm32-unknown-unknown aarch64-apple-darwin x86_64-apple-darwin
bash scripts/package-macos.sh
```

Set `CODESIGN_IDENTITY` and `NOTARY_PROFILE` to sign and notarize the disk image.

The demo uses fictional records and opens without connecting to Hugging Face. Select a specific screen with `--demo-page setup`, `details`, `collapsed`, `analytics`, `audit`, or `settings`.

## Data and source

Tauri hosts the original HTML and CSS in WebView2 on Windows and WebKit on macOS. Rust compiled to WebAssembly implements the interface behavior. The app connects directly to Hugging Face, keeps its live credential in the backend worker, and uses Windows DPAPI for protected data in `%APPDATA%\hf-access-desk`. On macOS, the same files live in `~/Library/Application Support/hf-access-desk`, encrypted with AES-256-GCM using a random key in the login Keychain. Settings and the version of the last update notification are stored alongside the protected files. Uninstalling preserves the application data. [Windows Data Protection API](https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata)

| Path | Purpose |
| --- | --- |
| `renderer/`, `public/` | Rust interface logic and the original HTML, CSS, and artwork |
| `src/hub.rs`, `src/backend.rs` | Hugging Face operations and background work |
| `src/storage.rs`, `src/storage/` | Local files with DPAPI (Windows) and Keychain (macOS) protection |
| `src/desktop/`, `src/updates.rs` | System notifications and verified GitHub updates |
| `installer/` | Windows installer and upgrade process |

HF Access Desk is an independent community project. All names and records in the screenshots are fictional. [Release history](CHANGELOG.md) · [Report a bug](https://github.com/samanjoy2/hf-manual/issues)
