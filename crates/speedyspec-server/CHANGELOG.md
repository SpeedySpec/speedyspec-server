# Changelog

## [0.6.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-v0.6.0...speedyspec-server-v0.6.1) (2026-12-21)


### Bug Fixes

* **deps:** main builds again (h3 revert, minisign 0.11, rusqlite 0.44) ([#297](https://github.com/SpeedySpec/speedyspec-server/issues/297)) ([5d62f25](https://github.com/SpeedySpec/speedyspec-server/commit/5d62f252e4672f790679fd499ecd592122b2f044))


### Build System

* **deps:** bump h3 from 0.0.8 to 0.0.9 ([#288](https://github.com/SpeedySpec/speedyspec-server/issues/288)) ([c1a6a89](https://github.com/SpeedySpec/speedyspec-server/commit/c1a6a8982665b457afb3b92d083990902d99dc19))
* **deps:** bump minisign from 0.10.0 to 0.11.0 ([#290](https://github.com/SpeedySpec/speedyspec-server/issues/290)) ([1875aee](https://github.com/SpeedySpec/speedyspec-server/commit/1875aee9ad019d952f6ce26593f61ffe5ff14e7b))

## [0.6.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-v0.5.1...speedyspec-server-v0.6.0) (2026-12-12)


### Features

* **admin:** speedyspec-server runs the runtime's front for admin-api apps ([#265](https://github.com/SpeedySpec/speedyspec-server/issues/265)) ([a48168e](https://github.com/SpeedySpec/speedyspec-server/commit/a48168e072d20c3c3efc523566805920a8597c69))


### Bug Fixes

* **admin:** phase 6 final review: token scopes across members, members can't act as the server ([#271](https://github.com/SpeedySpec/speedyspec-server/issues/271)) ([01dd1b0](https://github.com/SpeedySpec/speedyspec-server/commit/01dd1b06a6075405f1252c6bdd63d3c921cde925))

## [0.5.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-v0.5.0...speedyspec-server-v0.5.1) (2026-12-10)


### Bug Fixes

* main's CI failures (certificate reload race, live e2e without PHP, stale features test) ([#238](https://github.com/SpeedySpec/speedyspec-server/issues/238)) ([87c826b](https://github.com/SpeedySpec/speedyspec-server/commit/87c826b60b23debda903576778cc424c71a353b9))


### Build System

* **deps:** bump toml from 0.9.12+spec-1.1.0 to 1.2.1+spec-1.1.0 ([#242](https://github.com/SpeedySpec/speedyspec-server/issues/242)) ([2321a46](https://github.com/SpeedySpec/speedyspec-server/commit/2321a46d86335987eb4b9e45f8d12a95c88f9dfe))

## [0.5.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-v0.4.7...speedyspec-server-v0.5.0) (2026-12-07)


### Features

* **server:** live mounts for WebSocket and WebTransport ([#212](https://github.com/SpeedySpec/speedyspec-server/issues/212)) ([e28c201](https://github.com/SpeedySpec/speedyspec-server/commit/e28c2011e13d8875ca16d94b9f1e5743496976df))

## [0.4.7](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-v0.4.6...speedyspec-server-v0.4.7) (2026-12-05)

## [0.4.6](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-v0.4.5...speedyspec-server-v0.4.6) (2026-12-05)

## [0.4.5](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-v0.4.4...speedyspec-server-v0.4.5) (2026-12-03)

## [0.4.4](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-v0.4.3...speedyspec-server-v0.4.4) (2026-11-30)


### Bug Fixes

* **build:** restore the dependencies release PR [#154](https://github.com/SpeedySpec/speedyspec-server/issues/154) reverted ([#161](https://github.com/SpeedySpec/speedyspec-server/issues/161)) ([c7b72ba](https://github.com/SpeedySpec/speedyspec-server/commit/c7b72bac0cdfa4cdfa89ef0b52d67be7334023d9))

## [0.4.3](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-v0.4.2...speedyspec-server-v0.4.3) (2026-11-29)

## [0.4.2](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-v0.4.1...speedyspec-server-v0.4.2) (2026-11-29)

## [0.4.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-v0.4.0...speedyspec-server-v0.4.1) (2026-11-29)

## [0.4.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-v0.3.1...speedyspec-server-v0.4.0) (2026-11-27)


### Features

* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump minisign from 0.7.9 to 0.10.0 ([#127](https://github.com/SpeedySpec/speedyspec-server/issues/127)) ([e5a6fd1](https://github.com/SpeedySpec/speedyspec-server/commit/e5a6fd1d04f56ccf163ade470435f7f5c8154942))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))

## [0.3.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-v0.3.0...speedyspec-server-v0.3.1) (2026-11-24)


### Bug Fixes

* **wp-cron:** run each multisite site's cron in its own request ([#110](https://github.com/SpeedySpec/speedyspec-server/issues/110)) ([7dec438](https://github.com/SpeedySpec/speedyspec-server/commit/7dec4386f85def904c07fc01df5ccbc43e168042))

## [0.3.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-v0.2.2...speedyspec-server-v0.3.0) (2026-11-22)


### Features

* **wp-cron:** WordPress's cron scheduling API in Rust, every write a compare-and-swap ([#86](https://github.com/SpeedySpec/speedyspec-server/issues/86)) ([97fdc98](https://github.com/SpeedySpec/speedyspec-server/commit/97fdc98fd55444b5036e23f2b4301231ac4f260c))


### Bug Fixes

* **release-smoke:** the smoke tests' runtime manifests report the pinned FFmpeg ([#94](https://github.com/SpeedySpec/speedyspec-server/issues/94)) ([717af2b](https://github.com/SpeedySpec/speedyspec-server/commit/717af2b2e2b7fff6b76aa67e3f6c57b780941814))

## [0.2.2](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-v0.2.1...speedyspec-server-v0.2.2) (2026-11-22)

## [0.2.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-v0.2.0...speedyspec-server-v0.2.1) (2026-11-22)

## [0.2.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-v0.1.2...speedyspec-server-v0.2.0) (2026-11-22)


### Features

* guarantee ext-sodium, and WordPress's sodium functions in Rust ([#61](https://github.com/SpeedySpec/speedyspec-server/issues/61)) ([5caf81f](https://github.com/SpeedySpec/speedyspec-server/commit/5caf81f97db45d4e3c5ce6180d727174f80a3563))


### Build System

* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))

## [0.1.2](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-v0.1.1...speedyspec-server-v0.1.2) (2026-11-21)

## [0.1.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-v0.1.0...speedyspec-server-v0.1.1) (2026-11-21)

## 0.1.0 (2026-11-21)


### Continuous Integration

* release the server and the PHP runtime, with indexes on Pages ([#11](https://github.com/SpeedySpec/speedyspec-server/issues/11)) ([92263dd](https://github.com/SpeedySpec/speedyspec-server/commit/92263dd52a873ec9658ada0950cd7a0b191a3443))
