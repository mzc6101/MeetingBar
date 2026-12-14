# Contributing to MeetingBar

MeetingBar welcomes focused bug fixes, meeting-service integrations, reliability improvements, translations, and documentation updates.

## GitHub Workflow

Use GitHub issues for public bugs and feature requests. Keep pull requests small enough to review in one pass, and describe:

* What changed and why
* User-visible behavior changes
* Tests or validation commands you ran
* Any dependency, entitlement, signing, URL scheme, script, workflow, or base-localization changes

## Bug Reports

Good bug reports include:

* MeetingBar version and macOS version
* Calendar provider: macOS Calendar or Google Calendar
* Meeting service when relevant: Zoom, Google Meet, Microsoft Teams, Webex, etc.
* Steps to reproduce
* Expected behavior and actual behavior
* Whether manual refresh, relaunch, or reconnect changes the result
* Sanitized event title, description, location, URL fields, screenshots, or logs when useful

## Building Locally

MeetingBar is a Rust workspace (`core/` for logic, `app/` for the AppKit shell via `objc2`). You need a Rust toolchain and macOS 14+.

```bash
make build    # debug build
make test     # cargo test --workspace
make lint     # clippy, warnings are errors
make install  # build MeetingBar.app and install it in /Applications
```

Google sign-in needs your own OAuth client (Desktop app) in `secrets/google_oauth_client.json` (see the README). The file is gitignored; never commit credentials.

## Architecture And Dependencies

Read [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) before changing app flow, calendar providers, meeting-link detection, notifications, status-bar rendering, settings, package dependencies, entitlements, or release-sensitive configuration.

Dependencies are declared in the crates' `Cargo.toml` files and pinned by `Cargo.lock`. Keep `core` free of AppKit and other macOS frameworks.

Describe user-visible changes in the PR so the maintainer can prepare [GitHub Release notes](https://github.com/leits/MeetingBar/releases) when publishing. Do not update an in-repository changelog for each contribution. Refer to [`docs/TESTING.md`](docs/TESTING.md) for choosing the appropriate test layer.

## License

By contributing, you agree that your contributions are licensed under the Apache License 2.0.
