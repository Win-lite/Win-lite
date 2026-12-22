# Security Policy

## Supported Versions

Security fixes are provided for the latest minor release line only:

| Version | Supported |
| --- | --- |
| `0.4.x` | Yes |
| `< 0.4.0` | No |

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.

Instead, report vulnerabilities privately via GitHub's **Private Vulnerability Reporting**:

- [Submit a private security advisory](https://github.com/Watchdogitsme/Win-lite/security/advisories/new)

Please include:
1. A clear description of the issue and potential impact.
2. Steps to reproduce (or a minimal proof of concept).
3. The affected Win-Lite version and Windows build number.

We will acknowledge reports as promptly as possible, work on a fix, and coordinate disclosure once a patched release is available.

## Security Model & Verification

- Win-Lite performs 100% per-user (`HKCU`) shell integration, requires no administrator privileges, collects no telemetry, and never modifies Windows system files or `Winlogon\Shell`.
- Release artifacts are built from this public repository on GitHub-hosted runners and include `SHA256SUMS.txt` plus **GitHub Build Provenance Attestations** (SLSA / Sigstore). See [CODE_SIGNING.md](CODE_SIGNING.md) for verification instructions (`gh attestation verify` and `Get-FileHash`).
