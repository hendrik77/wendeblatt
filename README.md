# Wendeblatt

**Guided two-pass duplex scanning for single-sided ADF scanners on macOS, with
direct upload to [Paperless-ngx](https://docs.paperless-ngx.com/).**

> **Status:** v0.1 (feature complete, owner review pending). The core library,
> the eSCL client, a mock scanner and the CLI work end to end **against the mock
> scanner**: scan two passes, resolve mismatches, export one PDF. Nothing has been
> tested on a real scanner yet (v0.2). Upload to Paperless-ngx works (tested against the mock and Paperless-ngx 2.20.5). See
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

## Sending to Paperless-ngx

Create an API token in your Paperless-ngx profile (each user has their own), then:

```sh
# Prompts without echo; a pasted web-UI URL such as .../dashboard is reduced to the base.
wendeblatt server add home --url https://paperless.example.ts.net:3006/dashboard
# Or from a password manager, nothing on the command line (Bitwarden example):
bw get password paperless-home | wendeblatt server set-token home --token-stdin
wendeblatt server test home
wendeblatt scan start --profile invoice && wendeblatt scan pass2
wendeblatt send --title "Gas bill" --tag scan      # or: scan start --send (simplex)
wendeblatt session check                           # after `send --no-wait`
wendeblatt doctor                                  # what is wrong, with hints
```

The token is stored only in the macOS Keychain. `http://` servers need
`allow_insecure_http = true` in the config entry (not available as a flag). A private
CA goes in `ca_file`. Requires Paperless-ngx 2.16.0 or newer.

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

- macOS 14 or later on Apple Silicon (Intel Macs are not supported)
- A scanner with eSCL/AirScan support and an ADF
- A Paperless-ngx 2.x instance (for upload; local PDF export works without it)

## Building

A Rust workspace (edition 2024, MSRV 1.89):

```sh
cargo build --release -p wendeblatt-cli     # target/release/wendeblatt
cargo test --workspace
```

See [`CONTRIBUTING.md`](CONTRIBUTING.md) for the full set of checks (format, clippy,
`cargo deny`, `cargo audit`, macOS target).

## Quick start with the mock scanner

No scanner needed. In one terminal start the mock eSCL scanner (3 sheets, so 3 front
and 3 back pages; it prints its URL):

```sh
cargo run -p wendeblatt-scanner --features mock --example mock-escl -- --pages 3
# Mock eSCL scanner listening on http://127.0.0.1:PORT/eSCL
```

In another terminal, with a throw-away store and config (`WENDEBLATT_HOME` and
`WENDEBLATT_CONFIG` are for tests and development):

```sh
export WENDEBLATT_HOME=$(mktemp -d) WENDEBLATT_CONFIG=$(mktemp -d)/config.toml
cat > "$WENDEBLATT_CONFIG" <<'TOML'
schema_version = 1
[[scanners]]
name = "mock"
url = "http://127.0.0.1:PORT/eSCL"      # the URL printed by the mock
[[profiles]]
slug = "demo"
scanner = "mock"
TOML

cargo build -p wendeblatt-cli
W=target/debug/wendeblatt
$W scan start --profile demo     # pass 1: the front sides
$W scan pass2                    # "flip the stack", pass 2: the back sides
$W export -o out.pdf             # 6 pages, interleaved in the right order
```

The mock numbers its pages 1 to 6 in the image, so you can open `out.pdf` and check
the order. Try the failure paths too: restart the mock with `--back-pages 2` (the
last sheet has no back: `export` exits 20, then `session resolve --accept-default`),
or `--jam-at 2` (`scan pass2` exits 12, run it again), and add `--json` to any
command. `wendeblatt --help` lists all commands; `wendeblatt config path` prints where
everything lives. On a real scanner, use `http://<scanner-ip>/eSCL` (or the tailnet
name) as `url` and run the flow the same way; the real-device behaviour is checked in
v0.2.

## License

[MIT](LICENSE)
