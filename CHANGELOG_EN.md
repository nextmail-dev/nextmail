# Changelog

Release notes for NextMail. Versions follow [Semantic Versioning](https://semver.org/).

## [1.2.0] - 2026-11-28

### Improved

- Faster, more responsive mail syncing: multiple folders now sync concurrently, prioritizing the folder you are currently viewing and newest messages first while automatically adapting connection limits to each mail provider.
- Incoming messages now stream smoothly into the list as they arrive, significantly reducing lag as large mailboxes grow and preventing messages from disappearing while scrolling through pages.
- Official Linux x64 desktop support with DEB, RPM, and AppImage packages.

### Fixed

- Fixed clicking native macOS system notifications failing to bring NextMail to the front or jump to the corresponding message; clicking either banners or Notification Center history now restores the app from background, minimized, or tray states and opens the message.

## [1.1.1] - 2026-10-29

### Improved

- Clicking a system new-mail notification restores NextMail and opens the corresponding message. A summary notification opens the last message in that batch.
- On Windows, only clicks on currently displayed banners are supported. Notification Center history and locating a message after the app has fully quit are not supported.

### Fixed

- Fixed development startup after upgrading dependencies.

## [1.1.0] - 2026-10-29

### Added

- Added optional system notifications, with a count summary or the last new message's preview when multiple messages arrive.

### Improved

- Expanded mail-server discovery for common providers and custom domains.

### Fixed

- Fixed theme and UI issues.
- Fixed template and signature editor windows failing to open.

## [1.0.1] - 2026-10-29

### Improved

- Introduced Nova as the default interface style, with Lyra still available through visual style previews in settings.
- Added drag-and-drop for single or multiple messages into folders and favorites.
- Improved folder sorting previews and simplified navigation selection styles.

## [1.0.0] - 2026-10-27

### Improved

- Redesigned the rich-text composer, adding system font previews, custom sizes, and more text colors.
- Added editing and resending sent messages, and improved preservation of server drafts.
- Refined light and dark UI across the workspace.

### Fixed

- Fixed long waits when searching with three or more characters across both the current folder and the full account.

## [0.9.0] - 2026-09-12

### Improved

- Prepare a short plain-text preview when new messages arrive, with stable list height and no automatic full-body or attachment download.
- Refined English and Chinese UI, system appearance defaults, icons, and title-bar styling.

## [0.8.8] - 2026-09-11

### Improved

- Bounded virtual-list measurements, observers, body-query caches, and incoming event pressure during large syncs.
- Added safer error classification and structured, redacted logging.

### Fixed

- Fixed accumulated measurement-cache memory growth and repeated background preference errors.

## [0.8.7] - 2026-09-11

### Added

- Added a process-only bilingual demo mode with fictional business messages.

### Improved

- Introduced virtualized lists and bounded per-frame arrival handling, alongside reusable sync sessions.
- Updated project screenshots and app icon layout.

### Fixed

- Added recovery for non-standard BODYSTRUCTURE responses during folder sync.

## [0.8.6] - 2026-09-08

### Added

- Added account-scoped contact group management, including creation, renaming, deletion, search, and member selection.
- Added group-name completion in To, Cc, and Bcc fields, with duplicate-address removal and keyboard navigation.
