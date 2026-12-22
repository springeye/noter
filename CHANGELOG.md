# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0] - 2026-12-22

### Added

- Rune UI three-pane workspace (notes list / editor / detail)
- Todo aggregation view
- End-to-end sync engine with snapshot comparison and SSE (Server-Sent Events) push
- Account system: argon2 password hashing + JWT authentication
- Server hardening: CORS configuration and request rate limiting
- Full-text search with Chinese word segmentation
- BYOK (Bring Your Own Key) AI abstraction layer
- IndexedDB storage backend for the web client
- Docker deployment (`Dockerfile.server`, `docker-compose.yml`)
- Continuous integration workflow (GitHub Actions)

[Unreleased]: https://github.com/springeye/noter/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/springeye/noter/releases/tag/v0.1.0
