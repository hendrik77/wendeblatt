# Contributing to Wendeblatt

Thanks for helping. Wendeblatt is a small, security-focused tool; the rules below
keep it that way. The project language is English (code, comments, documentation,
commit messages).

## Before you start

* Read [`docs/SPECIFICATION.md`](docs/SPECIFICATION.md) (the contracts are in
  Appendix A) and [`PLAN.md`](PLAN.md). Behaviour that the specification does not
  define is not ready to be coded: open an issue or amend the specification first.
* Architecture decisions live in [`docs/adr/`](docs/adr/README.md).

## Build, test, lint

Requirements: Rust stable (the pinned channel in `rust-toolchain.toml`, installed
by `rustup`; it also installs the `aarch64-apple-darwin` target and the `rustfmt`
and `clippy` components). The minimum supported Rust version (MSRV) is **1.89**.

```sh
cargo build --workspace
cargo test --workspace
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo check --workspace --target aarch64-apple-darwin   # macOS-only code, no linking
cargo clippy --workspace --all-targets --target aarch64-apple-darwin -- -D warnings  # lints it too
cargo deny check                                        # cargo install --locked cargo-deny
cargo audit                                             # cargo install --locked cargo-audit
cargo +1.89 check --workspace --all-targets             # MSRV
```

CI runs the same commands on Linux (format, clippy, tests, `cargo deny`, `cargo
audit`, MSRV, clippy for the macOS target) and builds, lints and tests on macOS. All must pass before a merge.

Workspace layout:

| Path | Content |
| :--- | :--- |
| `crates/wendeblatt-core` | duplex logic, session store, PDF, blank detection, config model |
| `crates/wendeblatt-scanner` | `ScannerBackend` trait, eSCL client, mock scanner |
| `crates/wendeblatt-paperless` | Paperless-ngx client, secret store trait, mock server |
| `apps/wendeblatt-cli` | the `wendeblatt` binary |

### The mock scanner

`wendeblatt-scanner` has a cargo feature `mock`: a real in-process HTTP eSCL server
(`wendeblatt_scanner::mock`) with scripted jobs (n pages, jam at page k, `503` busy,
`404` versus `410` at the end, job not listed, malformed or oversized XML, slow pages,
cancel). The CLI integration tests (`apps/wendeblatt-cli/tests/`) use it together with
a temporary `WENDEBLATT_HOME` and `WENDEBLATT_CONFIG`; `cargo test --workspace` enables
the feature through the CLI's dev-dependency. The pages are JPEGs with a visible number
whose **width is `100 + number`**, which is how the tests verify the page order of an
exported PDF.

Run it by hand against the CLI (it prints the URL to put into the config):

```sh
cargo run -p wendeblatt-scanner --features mock --example mock-escl -- --pages 5
#   --back-pages M   back pass with M pages (0 = empty feeder)
#   --jam-at K       first back pass jams before page K
#   --page-delay MS  time per page (default 300), --port P, --root PATH
```

The jobs cycle: front pass, back pass (reverse order), front pass, and so on. The
README has a complete walk-through.

### The mock Paperless server and the secret store

`wendeblatt-paperless` has a feature `mock` (an in-process Paperless-ngx with scripted
uploads, tasks, taxonomy and optional TLS) and a feature `test-store`. The CLI's
dev-dependencies enable both; the integration tests then keep tokens in a file store
named by `WENDEBLATT_TEST_SECRET_DIR`. Release builds do not contain it, and CI
checks that. Never add a token-from-environment path.

The contract test against a real Paperless-ngx needs Docker:
`scripts/contract-test.sh [version]`.

On Linux, `cargo check` and `cargo clippy` with `--target aarch64-apple-darwin` need
`CC_aarch64_apple_darwin=true AR_aarch64_apple_darwin=true` because `ring` compiles C
(it only type-checks; do not put this in `.cargo/config.toml`, it would break native
macOS builds).

### Session store location in tests

The store root comes from `WENDEBLATT_HOME` (an absolute path), otherwise from the
platform cache directory (spec 6.1). Tests should pass an explicit temporary path to
`SessionStore::open` instead of touching the environment. The CLI additionally reads
`WENDEBLATT_CONFIG` (full path of the config file); the integration tests set both
for each test process.

## Code rules

* **No `unsafe`.** `unsafe_code = "forbid"` is set for the whole workspace.
* Clippy `pedantic` is enabled with a few documented exceptions in the root
  `Cargo.toml`; do not add `#[allow]` without a reason in a comment.
* Doc comments on every public item (`missing_docs` warns).
* Keep dependencies few and mainstream. A new dependency needs a one-line
  justification in `Cargo.toml` (or the ADR) and must pass `cargo deny check`.
  Licences must be permissive and compatible with MIT (see `deny.toml`).
* Pure logic first: duplex interleaving, state machines and parsers are tested with
  unit and property tests (`proptest`). Network behaviour is tested against the
  HTTP-level mock servers (ADR 0013), never against a real scanner in CI.
* Errors map to the exit-code table of spec 9.3 (`wendeblatt_core::ExitCode`);
  exit codes and `--json` fields are a public contract (SemVer).

## No secrets, ever

Never put tokens, passwords, certificates, real document content or personal data
in code, tests, fixtures, logs, issues or commits. Tokens exist only in the macOS
Keychain at runtime. Test tokens are obvious canaries (`canary-token-…`), and the
canary test must keep passing (ADR 0010). Report vulnerabilities privately as
described in [`SECURITY.md`](SECURITY.md).

## Commits and pull requests

* Branch per change, small commits.
* [Conventional Commits](https://www.conventionalcommits.org/): `type(scope):
  summary` with types `feat`, `fix`, `docs`, `test`, `refactor`, `perf`, `build`,
  `ci`, `chore`. Breaking changes carry `!` and a `BREAKING CHANGE:` footer. Examples:
  `feat(core): add session housekeeping`, `docs(adr): accept ADR 0007`.
* Every user-visible change is added to `CHANGELOG.md` under `[Unreleased]`
  ([Keep a Changelog](https://keepachangelog.com/en/1.1.0/)).
* Every change is reviewed in a separate pass before it is merged; review findings
  are stored in `docs/reviews/` (PLAN, "Engineering practices").

## Architecture decisions (ADRs)

A decision that changes the architecture, a public contract or a security property
needs an ADR:

1. Copy the template from [`docs/adr/README.md`](docs/adr/README.md) to
   `docs/adr/NNNN-short-title.md` (next free number).
2. Fill in Status (`Proposed`), Date, Related, Context, Decision, Consequences and
   Rejected alternatives. Keep it short and focused.
3. Add it to the index table in `docs/adr/README.md`.
4. When accepted, update the specification and `PLAN.md` where they refer to it.
   Do not rewrite an accepted ADR; supersede it.

## Release signing

Signing and notarization are described in
[`docs/adr/0006-code-signing-and-distribution.md`](docs/adr/0006-code-signing-and-distribution.md)
and [`docs/guides/apple-developer-id.md`](docs/guides/apple-developer-id.md). The
Apple Team ID is recorded here once the owner has enrolled: *not yet enrolled*.
