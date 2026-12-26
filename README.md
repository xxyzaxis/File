# Foldwick

A file manager for Windows, macOS and Linux, written in Rust.

## Build

```
cargo build --release -p fw-app -p fw-dialog -p fw-shellguard -p fw-elevate -p fw-launcher
```

## Online services

Updates, the add-on list and the theme list are off until they point at your own addresses:

| What | Where |
|---|---|
| Updates | `REPO` in `crates/fw-app/src/installer.rs` |
| Add-ons | `MANIFEST_URL` in `crates/fw-app/src/addons.rs` |
| Themes | `MANIFEST_URL` in `crates/fw-app/src/themes_market.rs` |

## License

MIT, see [LICENSE](LICENSE). Third-party parts are listed in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
Foldwick is based on MIT-licensed code; the original copyright line stays in the license file.
