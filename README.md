# Wendeblatt

**Guided two-pass duplex scanning for single-sided ADF scanners on macOS, with
direct upload to [Paperless-ngx](https://docs.paperless-ngx.com/).**

> **Status:** v0.1 in progress. The core library (duplex interleaving, session
> store, PDF assembly) is implemented and tested; the scanner client and the CLI
> commands follow. There is no usable scanning software yet. See
> [`PLAN.md`](PLAN.md) for the roadmap and [`CHANGELOG.md`](CHANGELOG.md) for
> progress.

*Wendeblatt* is German for "turn-over sheet". The project language is English.

## The problem

Many affordable scanners (for example the Epson EcoTank ET-3750) have an
automatic document feeder (ADF) that scans only one side of each sheet. Scanning a
double-sided stack today means two runs and manual re-sorting of the pages before
the result can be filed.

## What Wendeblatt will do

1. **Pass 1:** scan all front sides through the ADF.
2. **Flip:** the app tells you how many pages it saw and how to flip the stack.
3. **Pass 2:** scan all back sides.
4. **Check & merge:** verify that front and back counts match, interleave the
   pages (back sides arrive in reverse order) and show a preview where you can
   rotate, delete or reorder pages.
5. **Upload:** send one PDF to Paperless-ngx via its REST API, with optional title,
   correspondent, document type, tags and date.

Planned properties:

- Scanner access via eSCL/AirScan (network, local or via Tailscale), tested
  against an HTTP-level mock scanner.
- Paperless API token stored only in the macOS Keychain; HTTPS by default,
  custom root CA supported.
- Scriptable CLI (`wendeblatt`) with `--json` output and defined exit codes.
- Launcher integration for [Raycast](https://www.raycast.com/) (reference) and,
  best effort, [Tinycast](https://github.com/abue-ammar/tinycast) through one
  shared set of Script Commands.
- No cloud, no accounts, no telemetry. Scanned pages are kept only in a
  short-lived session until the upload is confirmed, then deleted.

## Documentation

| Document | Content |
| --- | --- |
| [`docs/SPECIFICATION.md`](docs/SPECIFICATION.md) | Functional and technical specification |
| [`docs/adr/`](docs/adr/README.md) | Architecture Decision Records (index with status) |
| [`docs/reviews/`](docs/reviews/) | Concept and code review reports |
| [`docs/guides/`](docs/guides/) | Owner guides (Apple Developer ID, signing, notarization) |
| [`SECURITY.md`](SECURITY.md) | Reporting vulnerabilities, supported versions, threat model link |
| [`PLAN.md`](PLAN.md) | Implementation plan, phases and review gates |
| [`CONTRIBUTING.md`](CONTRIBUTING.md) | Build, test, lint, commit convention, ADR process |
| [`docs/examples/config.example.toml`](docs/examples/config.example.toml) | Commented example configuration |
| [`CHANGELOG.md`](CHANGELOG.md) | Notable changes |

## Requirements (planned)

- macOS 14 or later (Apple Silicon or Intel, universal binary)
- A scanner with eSCL/AirScan support and an ADF
- A Paperless-ngx 2.x instance (for upload; local PDF export works without it)

## Building

A Rust workspace (edition 2024, MSRV 1.89):

```sh
cargo build --workspace
cargo test --workspace
```

See [`CONTRIBUTING.md`](CONTRIBUTING.md) for the full set of checks (format, clippy,
`cargo deny`, `cargo audit`, macOS target). The `wendeblatt` binary
(`apps/wendeblatt-cli`) is a skeleton until v0.1 part B; the session store location
can be overridden with `WENDEBLATT_HOME` (an absolute path, for tests and
development).

## License

[MIT](LICENSE)
