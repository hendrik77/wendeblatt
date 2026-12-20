# Raycast and Tinycast Script Commands

Seven Bash scripts that drive the `wendeblatt` CLI. They hold no logic and never touch
tokens; the CLI is the contract (spec FR-7, ADR 0003).

| Script | What it does |
| --- | --- |
| `scan-fronts.sh <profile>` | Pass 1, started detached; waits and notifies when the fronts are done |
| `scan-backs.sh` | Pass 2 of the active session (no session ID to type); notifies when done |
| `status.sh` | `scan status` of the active session |
| `cancel.sh` | `scan cancel` |
| `export-pdf.sh` | `export` to `~/Downloads/wendeblatt-<timestamp>.pdf` (mode 0600) |
| `send-to-paperless.sh [server]` | `send`, waits for the Paperless task |
| `doctor.sh` | `doctor` |

## Install

1. Install the CLI first (see "Install from source on macOS" in the main README).
2. Raycast: Settings, Extensions, Script Commands, "Add Script Directory", choose
   `integrations/raycast/scripts`. The commands appear under the package "Wendeblatt".
3. Tinycast (best effort): import the same directory. Nothing in the scripts is
   Tinycast-specific.

The scripts look for the binary at `/opt/homebrew/bin/wendeblatt`,
`/usr/local/bin/wendeblatt` and `$HOME/.cargo/bin/wendeblatt`, in this order. There is no
`PATH` lookup, no `eval` and no setting for a custom path. To use another location,
copy or link the binary into one of these.

## Flow

1. Run **Scan fronts** and enter the profile slug (for example `invoice-duplex`).
2. When the notification arrives, flip the stack (the order is handled by the profile).
3. Run **Scan backs**.
4. Run **Export PDF** or **Send to Paperless**.

## Troubleshooting

* **Exit 127, "wendeblatt not found":** the binary is in none of the three paths.
* **Exit 10, scanner not found:** macOS asks once per app for "Local Network" access.
  If you declined, enable it for Raycast (or Tinycast) in System Settings, Privacy &
  Security, Local Network. Run **Doctor** to see the hint.
* **Exit 31:** the scanner's TLS certificate changed or is not pinned. Run
  `wendeblatt scanner trust <name>` in a terminal.
* **A Keychain prompt appears:** see the README; "Always Allow" applies to the signed
  binary.
* **Exit 52:** a pass is still running; use **Status** or **Cancel scan**.

Check the scripts with `shellcheck -s bash integrations/raycast/scripts/*.sh` (CI does
the same).
