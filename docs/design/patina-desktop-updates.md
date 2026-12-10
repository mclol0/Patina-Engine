> **Retired design.** Patina ships as a standalone engine and editor. This document is historical and must not be used to design or integrate engine features. See the [current roadmap](../../TODO.md).

# Automatic updates for Patina Desktop

**Proposed desktop client design.** Patina checks for updates at startup and periodically while open. It downloads an eligible release in the background, activates it automatically at the next ordinary launch, and offers **Restart to update** for anyone who wants it sooner. A running game or unsaved Studio draft defers activation until the user finishes or saves and closes it.

## Establish trust before installation

The signed installer ships a pinned TUF root. Use a maintained TUF client to persist verified metadata and refresh root, timestamp, snapshot and targets. Process consecutive root versions, requiring each to satisfy both the previous and replacement root signature thresholds. Keep root signing keys offline. Reject expired update metadata, rollback and inconsistent versions. Resolve the selected channel, OS and architecture to a signed target with a build ID, byte length and SHA-256. Publish Patina's revocation list as a separate authenticated target. Check the latest verified list at activation and retain it for offline launches. [The Update Framework specification](https://theupdateframework.github.io/specification/latest/)

Download to a temporary file and verify its complete length and SHA-256 before unpacking. Verify Windows Authenticode signatures for the expected publisher. On macOS verify the expected Developer ID, code signature and Gatekeeper assessment, with a stapled notarization ticket for offline verification. Linux distribution packages use the selected package manager's signing and update policy. [Windows signing and verification](https://learn.microsoft.com/en-us/windows/win32/seccrypto/signtool) · [macOS distribution](https://developer.apple.com/macos/distribution/)

## Activate and recover

Stage the verified client in a separate version directory. Keep user projects, drafts, saves and installed game content outside this directory. Flush the completed installation and atomically replace the launcher's active-version record on the same volume. Serialize concurrent updater attempts. An interrupted download may resume against the same signed target, followed by full verification. Back off retries after network failures and report the space required if staging runs out of disk.

The new client reports healthy after opening its library and completing a local launch-readiness check. Until then retain the previous healthy version. If startup fails, restore a healthy build permitted by the latest trusted policy. When all installed builds are revoked, show recovery and fetch an authorized replacement. Backend deployments and game releases have independent version histories. Service compatibility is checked per launch. [Patina platform design](patina-platform.md)

## Acceptance checks

1. Install the stable target for the machine. Verify its digest and platform signature, restart, and confirm the displayed build ID and healthy state.
2. Rotate root keys across two versions. Accept the threshold-approved chain and reject an unsigned replacement, stale timestamp or rolled-back snapshot.
3. Supply truncated bytes, a full-length file with one byte changed, and a correctly hashed package from the wrong publisher. Each leaves the active build untouched.
4. Interrupt download, exhaust the staging space and interrupt active-record replacement separately. Relaunch twice and confirm each launch selects one complete installation.
5. Finish downloading during play and while editing an unsaved project. Confirm both sessions continue, then save, close and activate without changing project or save contents.
6. Fail the candidate's first launch. Restore the previous healthy version. Repeat with that version revoked and confirm recovery honors the cached revocation offline.
7. Update the desktop client alone. Confirm an installed compatible game retains its release ID and launches. Deploy a compatible backend change and confirm neither installed build changes.
