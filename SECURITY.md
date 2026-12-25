# Security Policy

IronKey is a bootable forensics and drive-recovery operating system. It bundles
tools that can read, image, carve, decrypt, mount, and alter storage media, and
that can reset local account passwords on Windows and Linux installations. Those
capabilities make both a clear security policy and a clear responsible-use
policy essential.

## Responsible use and legal notice

IronKey includes, among other things:

- Drive imaging, cloning, and secure-wipe tooling.
- File carving and deleted-file recovery (`photorec`, `foremost`, `testdisk`,
  `scalpel`, `sleuthkit`, and related utilities).
- Unlocking and mounting of encrypted volumes — LUKS 1/2 (`cryptsetup`),
  BitLocker (`dislocker`), and APFS/NTFS volumes.
- Local-account password clearing/reset for Windows (`chntpw`) and Linux
  (`chroot` + `chpasswd` / `/etc/shadow`).

**Use IronKey only on systems, drives, and media that you own or that you are
explicitly, lawfully authorized to access.** Accessing computers or data without
authorization — including recovering, decrypting, or bypassing authentication on
devices you do not own or administer — is illegal in most jurisdictions and may
carry serious criminal and civil penalties. You are solely responsible for
ensuring your use complies with all applicable laws, contracts, and policies.

IronKey is provided with **no warranty** under the terms of the AGPL-3.0-or-later
license. Imaging, formatting, cloning, wiping, and password-reset operations can
be destructive and irreversible. Always confirm the target device before running
any write operation.

### Non-destructive by default

IronKey is designed to be safe to boot:

- It runs entirely from the USB/ISO as a live system. Nothing is installed to
  the host machine.
- The root filesystem is a read-only squashfs with a **tmpfs overlay** — all
  changes live in RAM and are discarded on reboot.
- The host's internal drives are **not** mounted, modified, or written to on
  boot. Mounting and any write/destructive action (format, clone, wipe, password
  reset, kexec) are explicit, operator-initiated steps.
- Where supported, mount encrypted and foreign volumes read-only when your goal
  is inspection or evidence preservation.

## Supported versions

IronKey is pre-1.0 and under active development. Security fixes are applied to
the latest release and the `main` branch only. Older tagged releases do not
receive backported fixes — upgrade to the latest release.

| Version        | Supported          |
|----------------|--------------------|
| `main` / latest release | Yes       |
| Older releases | No                 |

Note that much of IronKey's functionality comes from upstream Debian packages
and third-party tools. Vulnerabilities in those components should be reported to
their respective projects; IronKey will pull in fixes as part of a rebuild. Each
rebuild uses current Debian bookworm packages, and the pinned prebuilt CLI
versions in `os/build.sh` are bumped as part of maintenance.

## Reporting a vulnerability

Please report security issues **privately** — do not open a public issue for a
vulnerability.

1. Preferred: open a private advisory via GitHub Security Advisories
   ("Report a vulnerability") on the repository:
   https://github.com/0xnullsect0r/IronKey/security/advisories/new
2. If that is unavailable, contact the maintainer through the contact details on
   the project site (https://www.aricummings.com/ironkey) rather than filing a
   public issue.

When reporting, please include:

- A description of the issue and its impact.
- Steps to reproduce (affected version/commit, host, boot mode, and the
  tool/panel involved).
- Any relevant logs or proof-of-concept.

Please allow a reasonable period for a fix before any public disclosure, and
coordinate disclosure timing with the maintainer. There is no bug-bounty program.
