# Lantern Deck

An open-source presentation editor for Windows. Part of the [Lantern](https://github.com/Bluetwinklez/lantern) apps.

## Install

- **[Lantern](https://github.com/Bluetwinklez/lantern)** installs the app and keeps it up to date.
- **[Lantern Suite setup](https://github.com/Bluetwinklez/lantern-suite)** installs all nine Lantern editors at once.
- **[Releases](https://github.com/Bluetwinklez/lantern-deck/releases)** has `lantern-deck-<version>-windows-x64.msi`. Check it against
  `SHA256SUMS.txt`.

Windows x64 only. The builds are not code-signed, so Windows asks before running them.

## Updates and network use

Lantern Deck does not check for updates by itself. It looks for a newer release only when you choose
Help > Check for Updates, or turn on "Check for updates when Lantern Deck starts" in Preferences (off by default).

## Command line and automation

`lantern-deck-cli` runs the same engine without the window: [MCP server](docs/mcp.md).

## Building from source

Rust 1.95 or newer. From the repository root:

```powershell
cargo run -p lantern-deck                                # start the app
cargo test --workspace --exclude xtask --exclude lantern-deck-web
./packaging/windows/package.ps1 -Arch x64                # build the MSI (needs WiX 5.0.2)
```

Release builds also use the `lantern-fonts` repository. The exact revisions and variables are in
[`.github/workflows/lantern.yml`](.github/workflows/lantern.yml). A push to `main` runs the tests and publishes a release when
the version in `Cargo.toml` is new. More: [architecture](docs/architecture.md), [file formats](docs/file-format-parity.md),
[known gaps](docs/gaps.md).

## Origin and licence

This is a modified version of an open-source project, licensed MIT OR Apache-2.0
(`LICENSE-MIT`, `LICENSE-APACHE`). The original copyright and third-party notices are kept in
`NOTICE`, `ATTRIBUTION.md` and `contributors/`. The end of `NOTICE` describes what was changed.
Lantern is not affiliated with or endorsed by the original authors.

Shared code lives in [lantern-libs](https://github.com/LanternSuite/lantern-libs), which also holds the
script that produces this tree from an upstream release (`rename/`).
