# Security Policy

## Supported versions

| Version | Supported          |
|---------|--------------------|
| 0.1.x   | :white_check_mark: |

## Reporting a vulnerability

Please do **not** report security vulnerabilities through public GitHub
issues, discussions, or pull requests.

Instead, report them privately via one of these channels:

1. **GitHub Security Advisories** (preferred): use
   [Private vulnerability reporting](https://github.com/springeye/noter/security/advisories/new)
   on the springeye/noter repository.
2. **Email**: security@springeye.dev
   *(placeholder — replace with the real security contact address before
   publishing this file)*

Include as much of the following as you can:

- Type of issue (e.g., auth bypass, injection, data exposure)
- Affected component/version and full paths of source files
- Step-by-step reproduction or proof of concept
- Impact and potential exploitation scenarios

## Response timeline

- **Acknowledgment**: within **48 hours** of your report, we will confirm
  receipt and begin triage.
- **Assessment**: we aim to give an initial severity assessment within one
  week.
- **Fix & disclosure**: we will work with you on a fix and coordinate a
  public disclosure date. We credit reporters by default unless you prefer
  to remain anonymous.

## Scope

In scope: the noter server (`crates/noter-server`), sync engine
(`crates/sync-engine`), storage layer, and the web/desktop clients.
Out of scope: issues in third-party code that are not reachable from
noter's own code, and social-engineering attacks.
