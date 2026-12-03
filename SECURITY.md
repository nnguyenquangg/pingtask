# Security policy

Pingtask reads private messages from your notifications, so security reports matter a lot.

## Reporting a vulnerability

Please **do not open a public issue**. Use GitHub's
[private vulnerability reporting](https://github.com/nnguyenquangg/pingtask/security/advisories/new)
instead. Include what an attacker can do, how to reproduce it (with made-up data), and the version.

You can expect a first answer within a week. Fixes are released as soon as they are ready, and
reporters are credited unless they ask not to be.

## In scope

- A crafted message that makes the AI CLI run tools, read files or change anything outside
  Pingtask's own store (prompt injection with side effects)
- Message text that runs as code or markup in the desktop app
- Pingtask writing to the macOS notification database, or reading apps the user did not choose
- Any data leaving the machine other than the analyzed text sent to the chosen AI CLI

## Supported versions

Only the latest release is supported.
