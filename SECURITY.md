# Security policy

## Supported versions

FocusView `1.0.x` on the current default branch is supported. Security fixes
are released as patch updates on GitHub Releases.

## Reporting a vulnerability

Please do not open a public issue for an exploitable defect. Use GitHub's
private vulnerability reporting ("Report a vulnerability" on the repository's
Security tab) so the report stays private until a fix is published.

Include, where possible: the exact build (commit SHA and, if you have it, the
executable SHA-256), the Windows version, the reproduction steps, and what an
attacker gains. Reports that only reproduce a crash without a security impact
are still useful — please say so explicitly.

## What this project handles

- **Local files.** The viewer reads images and folders the user opens. It does
  not modify originals; edits are exported as new files and existing
  destinations are protected from overwrite.
- **Provider credentials.** Optional AI provider keys (BYOK) are stored in the
  Windows Credential Manager under this application's own namespace. Keys are
  never written to the repository, logs or exported files, and are not
  forwarded to unrelated endpoints.
- **Photo content.** Images are never uploaded automatically. Sending an image
  to a provider requires an explicit, per-request user action.
- **Network.** There is no telemetry and no background phoning home. Network
  use is strictly opt-in: explicitly requested model or media-engine downloads,
  explicitly approved AI provider requests, and manual user-triggered
  "Check for updates" lookups against GitHub Releases.

## Out of scope

- Vulnerabilities in Windows, in the graphics driver, or in upstream
  dependencies that are not exploitable through this application. Dependency
  issues are still worth reporting privately.
- Issues that require the attacker to already have the user's local account.
