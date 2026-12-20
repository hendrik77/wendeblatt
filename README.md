# Wendeblatt

**Guided two-pass duplex scanning for single-sided ADF scanners on macOS, with
direct upload to [Paperless-ngx](https://docs.paperless-ngx.com/).**

> **Status:** v0.2 (feature complete, waiting for the hardware test, gate G2). The
> core library, the eSCL client with mDNS discovery and pinned HTTPS, the CLI,
> Paperless-ngx upload (tested against the mock, Paperless-ngx 2.20.5 and 3.5.1) and
> the Raycast Script Commands work end to end **against mocks**. Nothing has been
> tested on a real scanner yet; see the G2 checklist below. See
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
`allow_insecure_http = true` in the config entry (not available as a flag). A server
whose certificate a public CA vouches for (for example a Let's Encrypt certificate from
`tailscale cert`) needs nothing more; a private CA goes in `ca_file` and then replaces
the system trust for that server. Requires Paperless-ngx 2.16.0 or newer.
`server test` reads `/api/ui_settings/` and falls back to `/api/profile/` for accounts
without UI permissions (no user name is shown then).

## Install from source on macOS

Apple Silicon, macOS 14 or later. There is no signed release yet (v1.0), so you build it.

```sh
# 0. Apple's command line tools (git, and the C compiler and linker that cargo needs)
xcode-select --install          # skip if `git --version` already works

# 1. Rust toolchain (rust-toolchain.toml selects the current stable release and adds
#    rustfmt, clippy and the macOS target; the minimum supported version is 1.89)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
. "$HOME/.cargo/env"

# 2. Build and install to ~/.cargo/bin/wendeblatt
git clone --branch claude/brave-albattani-olz5rx https://github.com/hendrik77/wendeblatt.git && cd wendeblatt
# (the branch is needed until the first release is merged into main)
cargo install --path apps/wendeblatt-cli --locked

# 3. Sign ad hoc, so macOS can attribute Keychain and network permissions to the binary
codesign --force --sign - ~/.cargo/bin/wendeblatt
wendeblatt --version
```

Run `codesign` again after every reinstall (the Keychain "Always Allow" is tied to the
signature). Expected prompts:

* **Keychain:** the first token read or write asks to allow `wendeblatt`.
  Choose "Always Allow": with a plain "Allow" every command that reads the token asks
  again (`scan start --send` reads it twice, once before scanning and once for the
  upload), and a reinstall with a new signature asks again as well. The item is called
  "Wendeblatt - Paperless <server>" in Keychain Access (service
  `io.github.hendrik77.wendeblatt`).
* **Local Network:** the first scanner discovery or scan asks the app that started it
  (Terminal, Raycast) for local network access. If you declined,
  enable it in System Settings, Privacy & Security, Local Network. The CLI says so
  when discovery finds nothing (exit 10).

### First-time setup

```sh
wendeblatt scanner discover                       # lists scanners found by mDNS
wendeblatt scanner info <name-or-url>             # model, ADF, formats
wendeblatt scanner add office --uuid <uuid-from-discover>
# https scanners ask you to confirm the certificate fingerprint (trust on first use).
# If the https handshake with an older scanner fails (exit 31) and the scanner also
# offers plain http on your local network, add it over http instead:
wendeblatt scanner add office --uuid <uuid-from-discover> --prefer-http

wendeblatt server add home --url https://paperless.example.ts.net
bw get password paperless-home | wendeblatt server set-token home --token-stdin
wendeblatt server test home
```

Add a duplex profile to `~/Library/Application Support/Wendeblatt/config.toml`
(`wendeblatt config path` prints the location; all keys are in
[`docs/examples/config.example.toml`](docs/examples/config.example.toml)):

```toml
[[profiles]]
slug = "invoice-duplex"
display_name = "Invoice duplex 300 dpi grey"
scanner = "office"
server = "home"
mode = "duplex"
resolution_dpi = 300
color_mode = "greyscale"
paper_size = "a4"
```

Then `wendeblatt doctor` shows what is missing, and
`wendeblatt scan start --profile invoice-duplex` begins pass 1. The Raycast Script
Commands in [`integrations/raycast/`](integrations/raycast/README.md) wrap the same
steps. Logs (command names and exit codes, no document data) go to the directory printed by
`wendeblatt config path`. The hardware test is described in
[`docs/guides/g2-test-checklist.md`](docs/guides/g2-test-checklist.md).

## Documentation

| Document | Content |
| --- | --- |
| [`docs/SPECIFICATION.md`](docs/SPECIFICATION.md) | Functional and technical specification |
| [`docs/adr/`](docs/adr/README.md) | Architecture Decision Records (index with status) |
| [`docs/reviews/`](docs/reviews/) | Concept and code review reports |
| [`docs/guides/`](docs/guides/) | Owner guides (Apple Developer ID, signing, notarization, G2 hardware test checklist) |
| [`SECURITY.md`](SECURITY.md) | Reporting vulnerabilities, supported versions, threat model link |
| [`PLAN.md`](PLAN.md) | Implementation plan, phases and review gates |
| [`CONTRIBUTING.md`](CONTRIBUTING.md) | Build, test, lint, commit convention, ADR process |
| [`docs/examples/config.example.toml`](docs/examples/config.example.toml) | Commented example configuration |
| [`CHANGELOG.md`](CHANGELOG.md) | Notable changes |

## Requirements

- macOS 14 or later on Apple Silicon (Intel Macs are not supported); building from
  source needs the Xcode command line tools and Rust (see "Install from source on
  macOS")
- A scanner with eSCL/AirScan support and an ADF
- Paperless-ngx 2.16.0 or newer (tested with 2.20.5 and 3.5.1) for upload; local PDF
  export works without it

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
