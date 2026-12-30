# FocusView Rust — no-cost local Windows verification

**Status:** GitHub-hosted workflow `Windows Rust verification` (ID `382185682`) was remotely disabled on 2026-10-13 after GitHub blocked its runner due to account billing/spending-limit restrictions. GitHub Actions is NOT required for compilation, tests, or GitHub PR status.

This system runs exclusively on the authorized Windows laptop. It makes no paid API or GitHub Actions runner calls. GitHub's standard Commit Status REST API is used solely to attach a green result to the verified commit. The only ongoing costs are the laptop's power, storage, and internet connection for normal Git operations.

## What runs

```powershell
cargo fmt --all --check
cargo test --workspace --locked --all-targets
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo build --release --locked
```

Tests and strict Clippy cover every workspace package, including the independent
`focusview-library` core, `focusview-library-watch` adapter and
`focusview-metadata` header reader. A viewer-only check is insufficient for M6.

If any step fails, the local push hook returns nonzero and blocks the push. Results are recorded in ignored `artifacts/local-ci/last-run.json` and per-run logs in `artifacts/local-ci/runs/<run-id>`. These logs, binaries and test fixtures are never committed or uploaded.

The report records regular passed, failed and ignored totals separately by parsing actual Cargo suite summaries. No suite summary is a verification failure. Ignored native helpers must be run explicitly and are not counted as regular passing tests. Before accepting success, the verifier checks that HEAD has not changed and that a checkout which began clean remains clean. Cargo steps run with bounded timeouts and hidden windows, waiting on the owned Cargo process rather than detached descendant trees.

The optimized release step allows up to 30 minutes for the
single-job build, including ThinLTO on the local Windows host.

The release artifact is hashed with streaming .NET SHA256 and explicitly disposed
file/hasher objects. This keeps the exact-binary check available in minimal Git
hook environments where PowerShell's `Get-FileHash` script function is missing.
A hashing error still fails verification and blocks publication.

To put generated builds on a drive with more space, set `CARGO_TARGET_DIR`
in the PowerShell process that runs verification or the verified push.
The report records that directory and hashes its release executable.
Pass the same directory to `Build-Distribution.py --target-dir` when
packaging. The builder checks it against the report. Both tools default
to the checkout's `target` directory.

## One-time setup per local checkout

Verification sets `CARGO_INCREMENTAL=0` for its process and inherited Cargo
children and records the value in its report. Repeated verification variants
therefore do not accumulate incremental compiler caches. Ordinary development
builds and the user's persistent environment remain unchanged.

```powershell
cd <repo-root>
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\tools\ci\Install-LocalVerification.ps1
```

The installer sets **only this repository's** `core.hooksPath=.githooks`. It refuses to override another configured hooks directory. For new clones and worktrees, rerun that one-time setup.

## Recommended publish command (push + GitHub green status)

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\tools\ci\Push-VerifiedBranch.ps1
```

The ordinary `git push` remains guarded by the same pre-push hook. The wrapper additionally publishes `FocusView/local-windows: success` on GitHub **only after** the remote branch matches the clean, fully tested commit. It uses the already-connected `gh` login. It cannot claim success for a different SHA or dirty worktree.

To verify an existing already-pushed head and post its status (without a push):

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\tools\ci\Push-VerifiedBranch.ps1 -StatusOnly
```

To run tests without publishing or pushing:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\tools\ci\Invoke-LocalVerification.ps1
```

A troubleshooting-only `-AllowDirty` option verifies uncommitted working files but **cannot** produce a publishable GitHub status; never bypass it in releases.

## Limits and operational rules

The owned-process runner caches the native handle before waiting and rejects
unavailable exit codes. Windows PowerShell may otherwise expose a null exit
code, which an integer cast turns into zero. Run
`powershell.exe -NoProfile -File tools/ci/Test-ProcessRunner.ps1` to verify actual
zero/nonzero exits and a bounded owned-process timeout. Clippy failures must
stop the gate, never be inferred successful from partial logs.

- Local verification runs on normal pushes from this registered checkout. GitHub web edits, GitHub API commits, and pushes from other machines **do not trigger this local hook**. After such commits, fetch/checkout the exact remote head safely (preserve others' work), run verification, and use `-StatusOnly` to publish its status.
- There is no always-on background job, scheduled build, or hosted webhook service. No tests run while the laptop is off or inaccessible.
- A green commit status establishes source-level format/test/lint/build checks, not image-fidelity, full native UI acceptance, or automatic release packaging.
- GitHub's old failed Actions runs remain in its historical logs, but the disabled workflow will no longer start new hosted jobs. The tracked YAML has been switched to manual-only as an additional guard.
- GitHub commit status may fail if the `gh` login expires; the local build itself does not depend on GitHub authentication.
- The last-run artifact stays local and might contain machine/checkout metadata. Never upload it without explicit approval.
- Future automation could use a non-privileged Windows Task Scheduler job to poll remote heads and verify changed SHAs, but leave this opt-in so it doesn't consume CPU while the owner is using the PC.

## Restore GitHub Actions, if ever desired

Only after the repository owner opts in: change workflow triggers and run `gh workflow enable 382185682 -R cosmic-raz/FocusView`. The local verifier remains valid independently.
