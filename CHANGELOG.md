# Changelog

## v1.7.0

- Added a macOS version for Apple silicon and Intel Macs, distributed as a disk image.
- Protected saved data on macOS with a key kept in the login Keychain.
- Added macOS notifications, verified update downloads, and Command-key shortcuts.
- Replaced the browser prompt for forgetting a token with a native dialog.

## v1.6.1

- Restored the original interface design in a Tauri window.
- Implemented interface behavior in Rust WebAssembly and retained the Rust backend and protected data storage.
- Retried rate-limited requests and temporary Hugging Face outages. Decisions are never repeated when their outcome is uncertain.
- Fitted and centered the window on smaller screens, removed the white launch flash, and attached file dialogs to the window.
- Kept keyboard focus on the same request when the queue updates.
- Optimized the release build, reduced the bundled artwork, and stopped continuous repainting while idle.

## v1.6.0

- Rebuilt the Windows desktop interface, Hugging Face API client, background monitoring, and update flow in Rust.
- Preserved access to credentials, decisions, and analytics history from earlier Windows versions.
- Replaced the Electron distribution with a standalone Rust executable and NSIS installer.

## 1.5.0 — 2026-11-14

- Redesigned the interface with an Apple-inspired design system: frosted-glass sidebar and toolbar, borderless cards, larger titles, and refined spacing.
- Added Inter Variable as the app typeface and @formkit/auto-animate for toast motion, both bundled locally.
- Restyled controls with iOS-style checkboxes, selects, and switches, pill status badges, and gradient requester avatars.
- Rebuilt dialogs and the request details drawer as blurred sheets with spring animations, and gave the setup screen a soft glass card.
- Updated window background colors for the new dark and light palettes, and refreshed all README screenshots.

## 1.4.0 — 2026-10-21

- Added a separate Dataset Analytics section covering gated and open datasets across personal and writable organization namespaces.
- Added rolling 30-day and all-time download counts, likes, storage, repository dates, and access types, with coverage labels for unavailable metrics.
- Added dataset comparison charts, per-dataset drill-down, metric and time-range selectors, accessible observation tables, and CSV export.
- Added encrypted, account-specific local history with one observation per UTC day, up to two years of retention, and cached background refresh.
- Added import of Hugging Face Publisher Analytics CSV files for actual historical daily download charts. Missing dates and metrics are never inferred.
- Added optional Windows update notifications with per-version deduplication and a click-through to Settings & updates.
- Verified public Hub metadata, pagination, storage-detail requests, imports, unknown values, desktop alerts, browser flows, and the real sandboxed Electron renderer.
- Added a fictional-data analytics screenshot to the README.

## 1.3.1 — 2026-10-10

- Made dark mode the default for new and existing installations.
- Added Dark, Light, and Follow Windows appearance settings, persisted across restarts and updates.
- Applied shared theme colors to every screen, dialog, table, form control, and native window background.
- Applied the saved theme before the interface appears to avoid a bright startup flash.
- Added checks for legacy-settings migration, theme persistence, and live system-appearance changes.
- Refreshed all privacy-safe README screenshots in the default dark theme.

## 1.3.0 — 2026-10-10

- Redesigned the interface with a neutral desktop palette, system typography, compact summary counts, and consistent controls.
- Grouped access-request navigation, audit history, and settings in the sidebar.
- Improved request-table hierarchy with dataset names and namespaces, status icons, clearer decisions, and explicit details buttons.
- Added pagination with 10, 25, 50, or 100 rows per page and selections preserved across pages. CSV export still includes all filtered requests.
- Added approve/reject controls to the request-details drawer, a fixed decision footer, and readable form labels.
- Added Ctrl+K to search and Ctrl+B to toggle the sidebar, reduced-motion support, and accurate empty states.
- Added browser interaction checks for navigation, filtering, pagination, selection, exports, dialogs, and responsive layouts.
- Updated every README screenshot using fictional data.

## 1.2.0 — 2026-10-07

- Added automatic request refresh with configurable 1-, 5-, 15-, or 30-minute intervals.
- Added Windows notifications for newly detected pending requests, with an encrypted baseline to avoid duplicate alerts.
- Added automatic GitHub update checks, download progress, checksum verification, and an install-and-restart action.
- Added Settings & updates, available from both the dashboard and token setup.
- Replaced sidebar dots with distinct clock, checkmark, cross, and list icons, plus hover labels.
- Preserved the selected dataset filter during refresh and prevented multiple app instances from polling simultaneously.

## 1.1.0 — 2026-10-06

- Added a request-details drawer with submitted form answers and direct dataset, profile, and email links.
- Added requester history across every connected gated dataset.
- Added sorting by date, requester, dataset, or status, plus requested-date filters and one-click filter reset.
- Added an encrypted local audit log for successful access decisions with CSV and JSON exports.
- Added privacy-safe README screenshots for the request-details and audit-log workflows.

## 1.0.2 — 2026-10-06

- Made requester handles open their Hugging Face profiles in the default browser.
- Made requester email addresses open a Google search in the default browser.
- Added strict external-link validation for Hugging Face profiles, datasets, token settings, and Google email searches.
- Added a collapsible desktop sidebar that remembers the user's preference.
- Documented that the Windows installer supports both clean installation and in-place upgrades while preserving app data.

## 1.0.1 — 2026-09-26

- Added the custom dataset-shield application icon throughout the desktop interface and Windows build.
- Rebuilt the project README with release links, screenshots, security details, and source-build instructions.
- Added reproducible, privacy-safe screenshots generated entirely from fictional demo data.
- Replaced repository-dependent badges so release links render reliably for private repositories.

## 1.0.0 — 2026-09-26

First public Windows release of HF Access Desk.

- Review pending, accepted, and rejected requests across gated Hugging Face datasets.
- Approve, reject, reset, revoke, or return requests to pending.
- Bulk actions, search, dataset filtering, and CSV export.
- First-launch Hugging Face token setup with Windows DPAPI-backed encryption.
- Automatic discovery of personal and writable organization namespaces.
- Sandboxed Electron renderer with restricted IPC and external navigation.
- Assisted Windows installer with Desktop and Start Menu shortcuts.
