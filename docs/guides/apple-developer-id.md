# Guide: Apple Developer ID, code signing and notarization

**Audience:** project owner (decision 1 at gate G1)
**Goal:** sign and notarize the `wendeblatt` CLI and, later, `Wendeblatt.app`, so
that Gatekeeper accepts them, Keychain access stays stable across updates and a
Homebrew tap can ship them.

> Never commit certificates, `.p12`/`.p8` files or passwords, and never paste them
> into an issue, chat or log. They go into your local keychain and into GitHub
> Actions secrets only.

## Why it matters for Wendeblatt

- **Keychain:** a keychain item remembers which code may read it. With a stable
  Developer ID signature (same Team ID and identifier), updates keep access;
  unsigned or ad-hoc builds trigger a new prompt after every rebuild (CR-14).
- **Gatekeeper:** downloaded, un-notarized binaries are blocked by default.
- **Homebrew:** casks that fail Gatekeeper are being removed (CR-03).
- **Local Network permission and URL scheme:** need a stable, signed identity /
  `.app` bundle (CR-15, CR-16).

## Step 1 – Enrol in the Apple Developer Program (owner, once)

1. Make sure your Apple Account has **two-factor authentication** enabled.
2. Go to <https://developer.apple.com/programs/enroll/> and enrol as an
   **Individual**. The fee is 99 USD per year (billed in local currency).
   - *Individual:* your legal name is shown as the developer in macOS dialogs.
   - *Organization:* requires a legal entity and a D-U-N-S number; only worth it if
     Wendeblatt should appear under an organization name.
3. Wait for the confirmation e-mail (usually within 48 hours).
4. Note your **Team ID** (10 characters) from *Membership details* at
   <https://developer.apple.com/account>. It is not secret; it will appear in
   `CONTRIBUTING.md` and the release workflow.

## Step 2 – Create the Developer ID Application certificate (owner, on a Mac)

Only the *Account Holder* can create Developer ID certificates.

**Easiest way (Xcode):**
1. Install Xcode, open *Xcode → Settings → Accounts*, add your Apple Account.
2. Select the team → *Manage Certificates…* → **+** → **Developer ID Application**.

**Alternative (web portal):**
1. *Keychain Access → Certificate Assistant → Request a Certificate From a
   Certificate Authority…* → save the CSR to disk.
2. <https://developer.apple.com/account/resources/certificates/add> →
   **Developer ID Application** → upload the CSR → download and double-click the
   `.cer`.

Then verify:

```sh
security find-identity -v -p codesigning
# expect: "Developer ID Application: <Your Name> (<TEAMID>)"
```

**Back up** the certificate *with its private key*: in Keychain Access select
it → *Export…* → `.p12` with a strong password. Store the file and password in
your password manager (e.g. Bitwarden: the `.p12` as a file attachment, the
password in the same item). If the private key is lost you have to create a new
certificate.

*Developer ID Installer* is only needed for `.pkg` installers – not planned.

## Step 3 – Create notarization credentials (owner)

Use an **App Store Connect API key** (better for CI than an app-specific password):

1. <https://appstoreconnect.apple.com/access/integrations/api> → *Team Keys* →
   **+**, name `wendeblatt-notary`, role **Developer**.
2. Download the `AuthKey_<KEYID>.p8` file (**only possible once**; keep a copy
   in your password manager, e.g. as a Bitwarden attachment). Note the
   **Key ID** and the **Issuer ID** shown on that page.
3. Store the credentials in your local keychain:

```sh
xcrun notarytool store-credentials wendeblatt-notary \
  --key ~/Downloads/AuthKey_<KEYID>.p8 \
  --key-id <KEYID> \
  --issuer <ISSUER-ID>
```

## Step 4 – Identifiers (decided here, recorded in ADR 0006)

| Item | Value |
| --- | --- |
| Bundle identifier / code-signing identifier | `io.github.hendrik77.wendeblatt` |
| CLI identifier | `io.github.hendrik77.wendeblatt.cli` |
| Keychain service name | `io.github.hendrik77.wendeblatt` |

`io.github.<user>` is the conventional reverse-DNS prefix for projects without
their own domain. Change it now if you prefer another; changing it later breaks
Keychain access for existing installs.

## Step 5 – Sign and notarize manually (first test, on your Mac)

```sh
IDENTITY="Developer ID Application: <Your Name> (<TEAMID>)"

codesign --force --options runtime --timestamp \
  --identifier io.github.hendrik77.wendeblatt.cli \
  --sign "$IDENTITY" target/release/wendeblatt
codesign --verify --strict --verbose=2 target/release/wendeblatt

ditto -c -k --keepParent target/release/wendeblatt wendeblatt.zip
xcrun notarytool submit wendeblatt.zip --keychain-profile wendeblatt-notary --wait
```

- `--options runtime` enables the hardened runtime (required for notarization).
- A bare CLI binary **cannot be stapled**; Gatekeeper checks the notarization
  ticket online on first launch. `.app` bundles and `.dmg` files are stapled with
  `xcrun stapler staple Wendeblatt.app`.
- If notarization fails: `xcrun notarytool log <submission-id> --keychain-profile wendeblatt-notary`.

## Step 6 – GitHub Actions secrets (owner, when the release workflow exists)

Create a GitHub **environment** named `release` with *required reviewers = you*,
so secrets are only usable after your approval. Add these environment secrets:

| Secret | Content |
| --- | --- |
| `MACOS_CERT_P12_BASE64` | `base64 -i developer-id.p12` |
| `MACOS_CERT_PASSWORD` | password of the `.p12` |
| `APPLE_API_KEY_P8_BASE64` | `base64 -i AuthKey_<KEYID>.p8` |
| `APPLE_API_KEY_ID` | Key ID |
| `APPLE_API_ISSUER_ID` | Issuer ID |
| `APPLE_TEAM_ID` | Team ID |

The workflow imports the certificate into a temporary keychain, signs, notarizes
and deletes the keychain afterwards. Only tag-triggered release jobs use the
`release` environment; pull requests never see these secrets.

## Until enrolment is complete

Development continues without it: local builds are ad-hoc signed
(`codesign --force --sign - target/release/wendeblatt`). Expect a Keychain prompt
after every rebuild – choose *Allow*, not *Always Allow*, during development.

## Owner checklist

- [ ] Enrolled; Team ID noted
- [ ] Developer ID Application certificate created and `.p12` backed up
- [ ] API key created, `.p8` backed up, `notarytool store-credentials` done
- [ ] Identifier `io.github.hendrik77.wendeblatt` confirmed or changed
- [ ] Manual sign + notarize of a test build succeeded (Step 5)
- [ ] GitHub `release` environment with secrets created (Step 6)
