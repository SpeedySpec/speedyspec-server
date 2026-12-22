:robot: I have created a release *beep* *boop*
---


<details><summary>speedyspec-abilities-php: 0.11.0</summary>

## [0.11.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-abilities-php-v0.10.0...speedyspec-abilities-php-v0.11.0) (2026-12-22)


### Features

* **abilities:** the Abilities transport, with WP_Ability as a shim and every operation an ability ([#113](https://github.com/SpeedySpec/speedyspec-server/issues/113)) ([450dce9](https://github.com/SpeedySpec/speedyspec-server/commit/450dce9530e157fb30e6817d32335701423afb72))
* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Bug Fixes

* **deps:** build on sha2 0.11, hmac 0.13 and redis 1.8 ([#130](https://github.com/SpeedySpec/speedyspec-server/issues/130)) ([defa7b2](https://github.com/SpeedySpec/speedyspec-server/commit/defa7b2e94489cc044fa8e3cf823b4b853bfcef6))
* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
</details>

<details><summary>speedyspec-admin-comments: 0.4.0</summary>

## [0.4.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-comments-v0.3.1...speedyspec-admin-comments-v0.4.0) (2026-12-22)


###   BREAKING CHANGES

* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261))

### Features

* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261)) ([dbc837a](https://github.com/SpeedySpec/speedyspec-server/commit/dbc837a7275042e500723f75c29ee8fe9e039908))
</details>

<details><summary>speedyspec-admin-dashboard: 0.4.0</summary>

## [0.4.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-dashboard-v0.3.1...speedyspec-admin-dashboard-v0.4.0) (2026-12-22)


###   BREAKING CHANGES

* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261))

### Features

* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261)) ([dbc837a](https://github.com/SpeedySpec/speedyspec-server/commit/dbc837a7275042e500723f75c29ee8fe9e039908))
</details>

<details><summary>speedyspec-admin-extensions: 0.6.0</summary>

## [0.6.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-extensions-v0.5.1...speedyspec-admin-extensions-v0.6.0) (2026-12-22)


###   BREAKING CHANGES

* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261))

### Features

* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261)) ([dbc837a](https://github.com/SpeedySpec/speedyspec-server/commit/dbc837a7275042e500723f75c29ee8fe9e039908))
* **admin:** the extension routes (plugins, themes, directory, uploads, file editor) ([#215](https://github.com/SpeedySpec/speedyspec-server/issues/215)) ([9d15a1a](https://github.com/SpeedySpec/speedyspec-server/commit/9d15a1a0867e97972c4f612a15c1bbc82cda8b41))


### Bug Fixes

* **admin-extensions:** build query arguments as WordPress's add_query_arg() does ([#276](https://github.com/SpeedySpec/speedyspec-server/issues/276)) ([37a6a7c](https://github.com/SpeedySpec/speedyspec-server/commit/37a6a7c946f39c26c0bc21f05d777aebe87b4c64))
</details>

<details><summary>speedyspec-admin-journal-sql: 0.4.0</summary>

## [0.4.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-journal-sql-v0.3.2...speedyspec-admin-journal-sql-v0.4.0) (2026-12-22)


### Features

* **admin:** the offline journal (ss-admin-api phase 5) ([#219](https://github.com/SpeedySpec/speedyspec-server/issues/219)) ([d9e2154](https://github.com/SpeedySpec/speedyspec-server/commit/d9e21541bbe71cd34377bb5b7801ab4b41bbc802))
</details>

<details><summary>speedyspec-admin-links: 0.4.0</summary>

## [0.4.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-links-v0.3.1...speedyspec-admin-links-v0.4.0) (2026-12-22)


###   BREAKING CHANGES

* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261))

### Features

* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261)) ([dbc837a](https://github.com/SpeedySpec/speedyspec-server/commit/dbc837a7275042e500723f75c29ee8fe9e039908))
</details>

<details><summary>speedyspec-admin-media: 0.4.0</summary>

## [0.4.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-media-v0.3.1...speedyspec-admin-media-v0.4.0) (2026-12-22)


###   BREAKING CHANGES

* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261))

### Features

* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261)) ([dbc837a](https://github.com/SpeedySpec/speedyspec-server/commit/dbc837a7275042e500723f75c29ee8fe9e039908))
</details>

<details><summary>speedyspec-admin-members-sql: 0.5.0</summary>

## [0.5.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-members-sql-v0.4.2...speedyspec-admin-members-sql-v0.5.0) (2026-12-22)


### Features

* **admin:** connected installations at the hub: members, grants, My Sites ([#211](https://github.com/SpeedySpec/speedyspec-server/issues/211)) ([aebf12e](https://github.com/SpeedySpec/speedyspec-server/commit/aebf12ef3b2c5051adc2cf0a6dfc0b9fa9cec85d))
</details>

<details><summary>speedyspec-admin-parity: 0.7.0</summary>

## [0.7.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-parity-v0.6.0...speedyspec-admin-parity-v0.7.0) (2026-12-22)


###   BREAKING CHANGES

* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261))

### Features

* **admin:** API token connections: token auth, scopes and the hub's gateway ([#258](https://github.com/SpeedySpec/speedyspec-server/issues/258)) ([39e2865](https://github.com/SpeedySpec/speedyspec-server/commit/39e2865ac5a4de813289ec9f84ae1470534f73d8))
* **admin:** connected installations at the hub: members, grants, My Sites ([#211](https://github.com/SpeedySpec/speedyspec-server/issues/211)) ([aebf12e](https://github.com/SpeedySpec/speedyspec-server/commit/aebf12ef3b2c5051adc2cf0a6dfc0b9fa9cec85d))
* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261)) ([dbc837a](https://github.com/SpeedySpec/speedyspec-server/commit/dbc837a7275042e500723f75c29ee8fe9e039908))
* **admin:** the admin API shell (ss-admin-api phase 2) ([#205](https://github.com/SpeedySpec/speedyspec-server/issues/205)) ([b5748d6](https://github.com/SpeedySpec/speedyspec-server/commit/b5748d630fcce9e09deb408136f618ad56584a23))
* **admin:** the extension routes (plugins, themes, directory, uploads, file editor) ([#215](https://github.com/SpeedySpec/speedyspec-server/issues/215)) ([9d15a1a](https://github.com/SpeedySpec/speedyspec-server/commit/9d15a1a0867e97972c4f612a15c1bbc82cda8b41))
* **admin:** the offline journal (ss-admin-api phase 5) ([#219](https://github.com/SpeedySpec/speedyspec-server/issues/219)) ([d9e2154](https://github.com/SpeedySpec/speedyspec-server/commit/d9e21541bbe71cd34377bb5b7801ab4b41bbc802))
* **admin:** the People routes (users and privacy requests) ([#213](https://github.com/SpeedySpec/speedyspec-server/issues/213)) ([9b6c916](https://github.com/SpeedySpec/speedyspec-server/commit/9b6c9162309482513abee2181003fd5722a20fc7))
* **admin:** the settings screens in wp-admin/v1 ([#227](https://github.com/SpeedySpec/speedyspec-server/issues/227)) ([5031f96](https://github.com/SpeedySpec/speedyspec-server/commit/5031f96be0ab757a5b841f7b350518a8fde71675))
* **i18n:** text domain loading and WP_Textdomain_Registry in Rust ([#293](https://github.com/SpeedySpec/speedyspec-server/issues/293)) ([8f56cc5](https://github.com/SpeedySpec/speedyspec-server/commit/8f56cc5dafc1f86be82383da6e823a14d62b711f))
* **runtime:** the FastCGI front and a worker pool per connected installation ([#235](https://github.com/SpeedySpec/speedyspec-server/issues/235)) ([0ff54f7](https://github.com/SpeedySpec/speedyspec-server/commit/0ff54f73286af53d50b0b5ba43a49085618d7e7f))
* the admin API foundation: ss-admin-api/v1 in the PHP runtime ([#169](https://github.com/SpeedySpec/speedyspec-server/issues/169)) ([d95d5d1](https://github.com/SpeedySpec/speedyspec-server/commit/d95d5d134781e84e6a849a69130221f107b1780d))
* **wp-plugins:** native activation and the bound plugin API ([#272](https://github.com/SpeedySpec/speedyspec-server/issues/272)) ([7781ef5](https://github.com/SpeedySpec/speedyspec-server/commit/7781ef543dbdc8fa23a4f987664d337ba8a50368))


### Bug Fixes

* **admin-parity:** quote the parity binary in the recording scripts ([#240](https://github.com/SpeedySpec/speedyspec-server/issues/240)) ([cf2bf14](https://github.com/SpeedySpec/speedyspec-server/commit/cf2bf14d0e7f86078bd5ef0c3dc807aa05950bb5))


### Documentation

* **admin-parity:** record the activation exit as a documented break ([#277](https://github.com/SpeedySpec/speedyspec-server/issues/277)) ([590fe08](https://github.com/SpeedySpec/speedyspec-server/commit/590fe08a0a17c67cae193ce2ef9c5cce43416d69))
</details>

<details><summary>speedyspec-admin-php: 0.10.0</summary>

## [0.10.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-php-v0.9.0...speedyspec-admin-php-v0.10.0) (2026-12-22)


###   BREAKING CHANGES

* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261))

### Features

* **admin:** API token connections: token auth, scopes and the hub's gateway ([#258](https://github.com/SpeedySpec/speedyspec-server/issues/258)) ([39e2865](https://github.com/SpeedySpec/speedyspec-server/commit/39e2865ac5a4de813289ec9f84ae1470534f73d8))
* **admin:** connected installations at the hub: members, grants, My Sites ([#211](https://github.com/SpeedySpec/speedyspec-server/issues/211)) ([aebf12e](https://github.com/SpeedySpec/speedyspec-server/commit/aebf12ef3b2c5051adc2cf0a6dfc0b9fa9cec85d))
* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261)) ([dbc837a](https://github.com/SpeedySpec/speedyspec-server/commit/dbc837a7275042e500723f75c29ee8fe9e039908))
* **admin:** live transports for the admin API (WebSocket and WebTransport) ([#218](https://github.com/SpeedySpec/speedyspec-server/issues/218)) ([8233f01](https://github.com/SpeedySpec/speedyspec-server/commit/8233f01922eedc11faee8a251eeffe41efdfa78f))
* **admin:** the admin API shell (ss-admin-api phase 2) ([#205](https://github.com/SpeedySpec/speedyspec-server/issues/205)) ([b5748d6](https://github.com/SpeedySpec/speedyspec-server/commit/b5748d630fcce9e09deb408136f618ad56584a23))
* **admin:** the extension routes (plugins, themes, directory, uploads, file editor) ([#215](https://github.com/SpeedySpec/speedyspec-server/issues/215)) ([9d15a1a](https://github.com/SpeedySpec/speedyspec-server/commit/9d15a1a0867e97972c4f612a15c1bbc82cda8b41))
* **admin:** the offline journal (ss-admin-api phase 5) ([#219](https://github.com/SpeedySpec/speedyspec-server/issues/219)) ([d9e2154](https://github.com/SpeedySpec/speedyspec-server/commit/d9e21541bbe71cd34377bb5b7801ab4b41bbc802))
* **admin:** the People routes (users and privacy requests) ([#213](https://github.com/SpeedySpec/speedyspec-server/issues/213)) ([9b6c916](https://github.com/SpeedySpec/speedyspec-server/commit/9b6c9162309482513abee2181003fd5722a20fc7))
* **admin:** the settings screens in wp-admin/v1 ([#227](https://github.com/SpeedySpec/speedyspec-server/issues/227)) ([5031f96](https://github.com/SpeedySpec/speedyspec-server/commit/5031f96be0ab757a5b841f7b350518a8fde71675))
* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* **php:** WordPress-named natives declare WordPress's parameters, so named arguments work ([#298](https://github.com/SpeedySpec/speedyspec-server/issues/298)) ([053aa12](https://github.com/SpeedySpec/speedyspec-server/commit/053aa1259b9a7d2f3cea03e42f548fd831fcb320))
* **runtime:** the FastCGI front and a worker pool per connected installation ([#235](https://github.com/SpeedySpec/speedyspec-server/issues/235)) ([0ff54f7](https://github.com/SpeedySpec/speedyspec-server/commit/0ff54f73286af53d50b0b5ba43a49085618d7e7f))
* the admin API foundation: ss-admin-api/v1 in the PHP runtime ([#169](https://github.com/SpeedySpec/speedyspec-server/issues/169)) ([d95d5d1](https://github.com/SpeedySpec/speedyspec-server/commit/d95d5d134781e84e6a849a69130221f107b1780d))
* **users:** keys and nonces native (users port, phase 6) ([#217](https://github.com/SpeedySpec/speedyspec-server/issues/217)) ([745dc9c](https://github.com/SpeedySpec/speedyspec-server/commit/745dc9cef6c8e1c2cd954bf8cf9b65c749b06dfa))


### Bug Fixes

* **admin-extensions:** build query arguments as WordPress's add_query_arg() does ([#276](https://github.com/SpeedySpec/speedyspec-server/issues/276)) ([37a6a7c](https://github.com/SpeedySpec/speedyspec-server/commit/37a6a7c946f39c26c0bc21f05d777aebe87b4c64))
* **admin:** phase 6 final review: token scopes across members, members can't act as the server ([#271](https://github.com/SpeedySpec/speedyspec-server/issues/271)) ([01dd1b0](https://github.com/SpeedySpec/speedyspec-server/commit/01dd1b06a6075405f1252c6bdd63d3c921cde925))
* **admin:** register the members crates for release and keep their seams ([#214](https://github.com/SpeedySpec/speedyspec-server/issues/214)) ([3c128c5](https://github.com/SpeedySpec/speedyspec-server/commit/3c128c59060cab9f4afe59307893b106545d809d))
* **admin:** the detached admin never gets WordPress login cookies ([#269](https://github.com/SpeedySpec/speedyspec-server/issues/269)) ([af9e139](https://github.com/SpeedySpec/speedyspec-server/commit/af9e139da920a2e7268220fd58f5947417cbbdea))
* **deps:** build on ext-php-rs 0.17.0 with speedyspec-php 0.9.1, and fix the read_only test builds ([#251](https://github.com/SpeedySpec/speedyspec-server/issues/251)) ([4de35e5](https://github.com/SpeedySpec/speedyspec-server/commit/4de35e56a6535db5d1498c168043fe53967da3e5))


### Documentation

* **admin-parity:** record the activation exit as a documented break ([#277](https://github.com/SpeedySpec/speedyspec-server/issues/277)) ([590fe08](https://github.com/SpeedySpec/speedyspec-server/commit/590fe08a0a17c67cae193ce2ef9c5cce43416d69))


### Build System

* **deps:** bump ext-php-rs from 0.16.5 to 0.17.0 ([#233](https://github.com/SpeedySpec/speedyspec-server/issues/233)) ([3516d60](https://github.com/SpeedySpec/speedyspec-server/commit/3516d600de5d4510cde30adbce87d108addbdf96))
</details>

<details><summary>speedyspec-admin-posts: 0.4.0</summary>

## [0.4.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-posts-v0.3.1...speedyspec-admin-posts-v0.4.0) (2026-12-22)


###   BREAKING CHANGES

* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261))

### Features

* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261)) ([dbc837a](https://github.com/SpeedySpec/speedyspec-server/commit/dbc837a7275042e500723f75c29ee8fe9e039908))
</details>

<details><summary>speedyspec-admin-terms: 0.4.0</summary>

## [0.4.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-terms-v0.3.1...speedyspec-admin-terms-v0.4.0) (2026-12-22)


###   BREAKING CHANGES

* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261))

### Features

* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261)) ([dbc837a](https://github.com/SpeedySpec/speedyspec-server/commit/dbc837a7275042e500723f75c29ee8fe9e039908))
</details>

<details><summary>speedyspec-cache-routing: 0.12.0</summary>

## [0.12.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-cache-routing-v0.11.1...speedyspec-cache-routing-v0.12.0) (2026-12-22)


### Features

* persistent object cache, transients, network options and settings ([#19](https://github.com/SpeedySpec/speedyspec-server/issues/19)) ([0c9aa4d](https://github.com/SpeedySpec/speedyspec-server/commit/0c9aa4d3a4caa5b02efcc29e2069cfd4762d5f25))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-cache-sql: 0.9.0</summary>

## [0.9.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-cache-sql-v0.8.1...speedyspec-cache-sql-v0.9.0) (2026-12-22)


### Features

* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* the Caching Store and a native object cache ([#14](https://github.com/SpeedySpec/speedyspec-server/issues/14)) ([a151b7d](https://github.com/SpeedySpec/speedyspec-server/commit/a151b7d543fb5d1917173a3d8463c9e2237b86cc))


### Bug Fixes

* **deps:** build on sha2 0.11, hmac 0.13 and redis 1.8 ([#130](https://github.com/SpeedySpec/speedyspec-server/issues/130)) ([defa7b2](https://github.com/SpeedySpec/speedyspec-server/commit/defa7b2e94489cc044fa8e3cf823b4b853bfcef6))
* the data-and-options port's priority deferred findings ([#25](https://github.com/SpeedySpec/speedyspec-server/issues/25)) ([e419caf](https://github.com/SpeedySpec/speedyspec-server/commit/e419cafab065729c1399298d6b1a8791b5ce9016))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-data-sqlite: 0.9.0</summary>

## [0.9.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-data-sqlite-v0.8.1...speedyspec-data-sqlite-v0.9.0) (2026-12-22)


### Features

* port wpdb to Rust ([#13](https://github.com/SpeedySpec/speedyspec-server/issues/13)) ([1232e18](https://github.com/SpeedySpec/speedyspec-server/commit/1232e1849b61308d1b9794817a6d27681e8c03d0))
* **posts:** reading posts wired (posts and meta, phase 4) ([#136](https://github.com/SpeedySpec/speedyspec-server/issues/136)) ([05887e8](https://github.com/SpeedySpec/speedyspec-server/commit/05887e84f175a7913f4297e998d20ec7564a2753))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Bug Fixes

* **ci:** keep crates that need PHP out of the test job; wait on a signal in concurrent_writer_waits ([#23](https://github.com/SpeedySpec/speedyspec-server/issues/23)) ([9967738](https://github.com/SpeedySpec/speedyspec-server/commit/9967738e43571df40ba681ac715ec267d7db06e9))
* **deps:** main builds again (h3 revert, minisign 0.11, rusqlite 0.44) ([#297](https://github.com/SpeedySpec/speedyspec-server/issues/297)) ([5d62f25](https://github.com/SpeedySpec/speedyspec-server/commit/5d62f252e4672f790679fd499ecd592122b2f044))
* **options:** compare-and-swap without MD5(), which MySQL 9 lacks ([#150](https://github.com/SpeedySpec/speedyspec-server/issues/150)) ([962b5b2](https://github.com/SpeedySpec/speedyspec-server/commit/962b5b2e29cebc23ceb77cd5dba8f23d71fa6c9a))
* the data-and-options port's priority deferred findings ([#25](https://github.com/SpeedySpec/speedyspec-server/issues/25)) ([e419caf](https://github.com/SpeedySpec/speedyspec-server/commit/e419cafab065729c1399298d6b1a8791b5ce9016))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump rusqlite from 0.43.0 to 0.44.0 ([#289](https://github.com/SpeedySpec/speedyspec-server/issues/289)) ([9a54f29](https://github.com/SpeedySpec/speedyspec-server/commit/9a54f29943fa47df18fa853eb8e03acebc267677))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-operation-php: 0.7.0</summary>

## [0.7.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-operation-php-v0.6.0...speedyspec-operation-php-v0.7.0) (2026-12-22)


### Features

* **operation-php:** the unified operation API from PHP ([#72](https://github.com/SpeedySpec/speedyspec-server/issues/72)) ([d949c96](https://github.com/SpeedySpec/speedyspec-server/commit/d949c96b021459e79803ff24dfde3ccae4593ad2))
* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* **rest:** the unified operation API's REST transport ([#81](https://github.com/SpeedySpec/speedyspec-server/issues/81)) ([a97ae6a](https://github.com/SpeedySpec/speedyspec-server/commit/a97ae6a66a07587e90ab3f1507f5207cc2197559))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
</details>

<details><summary>speedyspec-pcre2-link-test: 0.1.14</summary>

### Dependencies


</details>

<details><summary>speedyspec-php-runtime: 2.2.1</summary>

## [2.2.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v2.2.0...speedyspec-php-runtime-v2.2.1) (2026-12-22)
</details>

<details><summary>speedyspec-rest-php: 0.13.0</summary>

## [0.13.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-rest-php-v0.12.0...speedyspec-rest-php-v0.13.0) (2026-12-22)


###   BREAKING CHANGES

* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261))

### Features

* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261)) ([dbc837a](https://github.com/SpeedySpec/speedyspec-server/commit/dbc837a7275042e500723f75c29ee8fe9e039908))
* **admin:** the admin API shell (ss-admin-api phase 2) ([#205](https://github.com/SpeedySpec/speedyspec-server/issues/205)) ([b5748d6](https://github.com/SpeedySpec/speedyspec-server/commit/b5748d630fcce9e09deb408136f618ad56584a23))
* **admin:** the offline journal (ss-admin-api phase 5) ([#219](https://github.com/SpeedySpec/speedyspec-server/issues/219)) ([d9e2154](https://github.com/SpeedySpec/speedyspec-server/commit/d9e21541bbe71cd34377bb5b7801ab4b41bbc802))
* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* **rest-php:** REST compatibility: the WP_REST_Server shim, legacy routes and rest_do_request ([#95](https://github.com/SpeedySpec/speedyspec-server/issues/95)) ([694b31b](https://github.com/SpeedySpec/speedyspec-server/commit/694b31b0073a0828d69b56cd0d17c286ab912f45))
* **rest:** the unified operation API's REST transport ([#81](https://github.com/SpeedySpec/speedyspec-server/issues/81)) ([a97ae6a](https://github.com/SpeedySpec/speedyspec-server/commit/a97ae6a66a07587e90ab3f1507f5207cc2197559))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* the admin API foundation: ss-admin-api/v1 in the PHP runtime ([#169](https://github.com/SpeedySpec/speedyspec-server/issues/169)) ([d95d5d1](https://github.com/SpeedySpec/speedyspec-server/commit/d95d5d134781e84e6a849a69130221f107b1780d))


### Bug Fixes

* **deps:** build on sha2 0.11, hmac 0.13 and redis 1.8 ([#130](https://github.com/SpeedySpec/speedyspec-server/issues/130)) ([defa7b2](https://github.com/SpeedySpec/speedyspec-server/commit/defa7b2e94489cc044fa8e3cf823b4b853bfcef6))
* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))


### Continuous Integration

* unblock main's seam check after the admin API foundation ([#171](https://github.com/SpeedySpec/speedyspec-server/issues/171)) ([986616b](https://github.com/SpeedySpec/speedyspec-server/commit/986616b60b811253745dc73d9a12bc7ebe8eea0d))
</details>

<details><summary>speedyspec-router: 0.7.0</summary>

## [0.7.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-router-v0.6.0...speedyspec-router-v0.7.0) (2026-12-22)


### Features

* **routing:** HTTP messages, a router, and WP_Rewrite in Rust ([#42](https://github.com/SpeedySpec/speedyspec-server/issues/42)) ([11473e7](https://github.com/SpeedySpec/speedyspec-server/commit/11473e7cb06b1ad60a9449d8072befa91bd212aa))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* **wp-rewrite:** route phase 1  rewrite core native ([#295](https://github.com/SpeedySpec/speedyspec-server/issues/295)) ([8d502a3](https://github.com/SpeedySpec/speedyspec-server/commit/8d502a3f8ffadf883439294c47758e7a5f2d8e9c))


### Bug Fixes

* **deps:** build on sha2 0.11, hmac 0.13 and redis 1.8 ([#130](https://github.com/SpeedySpec/speedyspec-server/issues/130)) ([defa7b2](https://github.com/SpeedySpec/speedyspec-server/commit/defa7b2e94489cc044fa8e3cf823b4b853bfcef6))
* **routing:** match WordPress in six places the rewrite port differed ([#45](https://github.com/SpeedySpec/speedyspec-server/issues/45)) ([4cb7726](https://github.com/SpeedySpec/speedyspec-server/commit/4cb7726a86ea4fd8a3125b0a823ad25d5424a702))
* **routing:** robustness fixes from the routing review ([#47](https://github.com/SpeedySpec/speedyspec-server/issues/47)) ([8653ba4](https://github.com/SpeedySpec/speedyspec-server/commit/8653ba4f63c5102720b10ac207ceb2f3158c22d2))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump fancy-regex from 0.20.2 to 0.21.0 ([#254](https://github.com/SpeedySpec/speedyspec-server/issues/254)) ([0371f28](https://github.com/SpeedySpec/speedyspec-server/commit/0371f28e0cf8e542a03b7862cacdb4fde8c67c2b))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-router-php: 0.7.0</summary>

## [0.7.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-router-php-v0.6.0...speedyspec-router-php-v0.7.0) (2026-12-22)


### Features

* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* **routing:** HTTP messages, a router, and WP_Rewrite in Rust ([#42](https://github.com/SpeedySpec/speedyspec-server/issues/42)) ([11473e7](https://github.com/SpeedySpec/speedyspec-server/commit/11473e7cb06b1ad60a9449d8072befa91bd212aa))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-router-presentation: 0.1.12</summary>

### Dependencies


</details>

<details><summary>speedyspec-secrets-options: 0.7.0</summary>

## [0.7.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-secrets-options-v0.6.2...speedyspec-secrets-options-v0.7.0) (2026-12-22)


### Features

* the Secrets API ([#178](https://github.com/SpeedySpec/speedyspec-server/issues/178)) ([29f892c](https://github.com/SpeedySpec/speedyspec-server/commit/29f892c70f305178718f69333d776c0b2de29678))
* **users:** keys and nonces native (users port, phase 6) ([#217](https://github.com/SpeedySpec/speedyspec-server/issues/217)) ([745dc9c](https://github.com/SpeedySpec/speedyspec-server/commit/745dc9cef6c8e1c2cd954bf8cf9b65c749b06dfa))


### Build System

* **deps:** bump base64 from 0.22.1 to 0.23.1 ([#174](https://github.com/SpeedySpec/speedyspec-server/issues/174)) ([d6b9297](https://github.com/SpeedySpec/speedyspec-server/commit/d6b9297571fcf42baed5b7a91f0b257f22bfeff8))
</details>

<details><summary>speedyspec-secrets-php: 0.7.0</summary>

## [0.7.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-secrets-php-v0.6.0...speedyspec-secrets-php-v0.7.0) (2026-12-22)


### Features

* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* the Secrets API ([#178](https://github.com/SpeedySpec/speedyspec-server/issues/178)) ([29f892c](https://github.com/SpeedySpec/speedyspec-server/commit/29f892c70f305178718f69333d776c0b2de29678))
* **users:** keys and nonces native (users port, phase 6) ([#217](https://github.com/SpeedySpec/speedyspec-server/issues/217)) ([745dc9c](https://github.com/SpeedySpec/speedyspec-server/commit/745dc9cef6c8e1c2cd954bf8cf9b65c749b06dfa))


### Build System

* **deps:** bump ext-php-rs from 0.16.5 to 0.17.0 ([#233](https://github.com/SpeedySpec/speedyspec-server/issues/233)) ([3516d60](https://github.com/SpeedySpec/speedyspec-server/commit/3516d600de5d4510cde30adbce87d108addbdf96))
</details>

<details><summary>speedyspec-server: 0.6.2</summary>

## [0.6.2](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-v0.6.1...speedyspec-server-v0.6.2) (2026-12-22)
</details>

<details><summary>speedyspec-server-infra-minisign: 0.5.0</summary>

## [0.5.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-infra-minisign-v0.4.1...speedyspec-server-infra-minisign-v0.5.0) (2026-12-22)


### Features

* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Bug Fixes

* **deps:** main builds again (h3 revert, minisign 0.11, rusqlite 0.44) ([#297](https://github.com/SpeedySpec/speedyspec-server/issues/297)) ([5d62f25](https://github.com/SpeedySpec/speedyspec-server/commit/5d62f252e4672f790679fd499ecd592122b2f044))


### Build System

* **deps:** bump minisign from 0.10.0 to 0.11.0 ([#290](https://github.com/SpeedySpec/speedyspec-server/issues/290)) ([1875aee](https://github.com/SpeedySpec/speedyspec-server/commit/1875aee9ad019d952f6ce26593f61ffe5ff14e7b))
* **deps:** bump minisign from 0.7.9 to 0.10.0 ([#127](https://github.com/SpeedySpec/speedyspec-server/issues/127)) ([e5a6fd1](https://github.com/SpeedySpec/speedyspec-server/commit/e5a6fd1d04f56ccf163ade470435f7f5c8154942))
* **deps:** bump minisign-verify from 0.2.5 to 0.3.0 ([#250](https://github.com/SpeedySpec/speedyspec-server/issues/250)) ([15298cd](https://github.com/SpeedySpec/speedyspec-server/commit/15298cdb94f137a04d39c983b729c789340c6724))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-server-presentation: 0.7.0</summary>

## [0.7.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-presentation-v0.6.1...speedyspec-server-presentation-v0.7.0) (2026-12-22)


### Features

* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* **server:** live mounts for WebSocket and WebTransport ([#212](https://github.com/SpeedySpec/speedyspec-server/issues/212)) ([e28c201](https://github.com/SpeedySpec/speedyspec-server/commit/e28c2011e13d8875ca16d94b9f1e5743496976df))


### Bug Fixes

* **deps:** main builds again (h3 revert, minisign 0.11, rusqlite 0.44) ([#297](https://github.com/SpeedySpec/speedyspec-server/issues/297)) ([5d62f25](https://github.com/SpeedySpec/speedyspec-server/commit/5d62f252e4672f790679fd499ecd592122b2f044))


### Build System

* **deps:** bump h3 from 0.0.8 to 0.0.9 ([#288](https://github.com/SpeedySpec/speedyspec-server/issues/288)) ([c1a6a89](https://github.com/SpeedySpec/speedyspec-server/commit/c1a6a8982665b457afb3b92d083990902d99dc19))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-wp-cron-options: 0.13.0</summary>

## [0.13.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-cron-options-v0.12.2...speedyspec-wp-cron-options-v0.13.0) (2026-12-22)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* **wp-cron:** run every site's due events on a multisite network ([#109](https://github.com/SpeedySpec/speedyspec-server/issues/109)) ([77666ab](https://github.com/SpeedySpec/speedyspec-server/commit/77666abada32c1343b95d86be1c836e9dce0c303))
* **wp-cron:** WordPress's cron scheduling API in Rust, every write a compare-and-swap ([#86](https://github.com/SpeedySpec/speedyspec-server/issues/86)) ([97fdc98](https://github.com/SpeedySpec/speedyspec-server/commit/97fdc98fd55444b5036e23f2b4301231ac4f260c))


### Code Refactoring

* **options:** other seams call the options contracts ([#143](https://github.com/SpeedySpec/speedyspec-server/issues/143)) ([fa4251f](https://github.com/SpeedySpec/speedyspec-server/commit/fa4251f389d53cb190409f0518b5b0114030fab1))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
</details>

<details><summary>speedyspec-wp-cron-php: 0.13.0</summary>

## [0.13.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-cron-php-v0.12.2...speedyspec-wp-cron-php-v0.13.0) (2026-12-22)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* **wp-cron-php:** ship the cron endpoint in the prepared release ([#114](https://github.com/SpeedySpec/speedyspec-server/issues/114)) ([11c98f8](https://github.com/SpeedySpec/speedyspec-server/commit/11c98f8a060ee5325781027f56ea156981cb20ad))
* **wp-cron:** run every site's due events on a multisite network ([#109](https://github.com/SpeedySpec/speedyspec-server/issues/109)) ([77666ab](https://github.com/SpeedySpec/speedyspec-server/commit/77666abada32c1343b95d86be1c836e9dce0c303))
* **wp-cron:** WordPress's cron scheduling API in Rust, every write a compare-and-swap ([#86](https://github.com/SpeedySpec/speedyspec-server/issues/86)) ([97fdc98](https://github.com/SpeedySpec/speedyspec-server/commit/97fdc98fd55444b5036e23f2b4301231ac4f260c))


### Bug Fixes

* **compat:** one release mirror that never writes through a link ([#103](https://github.com/SpeedySpec/speedyspec-server/issues/103)) ([0360bec](https://github.com/SpeedySpec/speedyspec-server/commit/0360bec85ddae1f7a8f543b1931d7a1e429e110c))
* **deps:** build on sha2 0.11, hmac 0.13 and redis 1.8 ([#130](https://github.com/SpeedySpec/speedyspec-server/issues/130)) ([defa7b2](https://github.com/SpeedySpec/speedyspec-server/commit/defa7b2e94489cc044fa8e3cf823b4b853bfcef6))
* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
* **wp-cron:** run each multisite site's cron in its own request ([#110](https://github.com/SpeedySpec/speedyspec-server/issues/110)) ([7dec438](https://github.com/SpeedySpec/speedyspec-server/commit/7dec4386f85def904c07fc01df5ccbc43e168042))


### Code Refactoring

* **options:** other seams call the options contracts ([#143](https://github.com/SpeedySpec/speedyspec-server/issues/143)) ([fa4251f](https://github.com/SpeedySpec/speedyspec-server/commit/fa4251f389d53cb190409f0518b5b0114030fab1))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
</details>

<details><summary>speedyspec-wp-crypto-php: 0.10.0</summary>

## [0.10.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-crypto-php-v0.9.0...speedyspec-wp-crypto-php-v0.10.0) (2026-12-22)


### Features

* guarantee ext-sodium, and WordPress's sodium functions in Rust ([#61](https://github.com/SpeedySpec/speedyspec-server/issues/61)) ([5caf81f](https://github.com/SpeedySpec/speedyspec-server/commit/5caf81f97db45d4e3c5ce6180d727174f80a3563))
* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Bug Fixes

* **compat:** one release mirror that never writes through a link ([#103](https://github.com/SpeedySpec/speedyspec-server/issues/103)) ([0360bec](https://github.com/SpeedySpec/speedyspec-server/commit/0360bec85ddae1f7a8f543b1931d7a1e429e110c))
* **deps:** build on sha2 0.11, hmac 0.13 and redis 1.8 ([#130](https://github.com/SpeedySpec/speedyspec-server/issues/130)) ([defa7b2](https://github.com/SpeedySpec/speedyspec-server/commit/defa7b2e94489cc044fa8e3cf823b4b853bfcef6))
* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
* the sodium port's review minors ([#74](https://github.com/SpeedySpec/speedyspec-server/issues/74)) ([51cf912](https://github.com/SpeedySpec/speedyspec-server/commit/51cf912812eaabcbd95638f5e6332e6c11920d18))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump base64 from 0.22.1 to 0.23.1 ([#174](https://github.com/SpeedySpec/speedyspec-server/issues/174)) ([d6b9297](https://github.com/SpeedySpec/speedyspec-server/commit/d6b9297571fcf42baed5b7a91f0b257f22bfeff8))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-wp-crypto-sodium: 0.8.0</summary>

## [0.8.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-crypto-sodium-v0.7.0...speedyspec-wp-crypto-sodium-v0.8.0) (2026-12-22)


### Features

* guarantee ext-sodium, and WordPress's sodium functions in Rust ([#61](https://github.com/SpeedySpec/speedyspec-server/issues/61)) ([5caf81f](https://github.com/SpeedySpec/speedyspec-server/commit/5caf81f97db45d4e3c5ce6180d727174f80a3563))
* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* WordPress's password hashing in Rust, argon2id by default, pluggables as container ports ([#77](https://github.com/SpeedySpec/speedyspec-server/issues/77)) ([19e900e](https://github.com/SpeedySpec/speedyspec-server/commit/19e900efab08ceb1d210ebb2d2d5a917d97fc3e4))


### Bug Fixes

* the sodium port's review minors ([#74](https://github.com/SpeedySpec/speedyspec-server/issues/74)) ([51cf912](https://github.com/SpeedySpec/speedyspec-server/commit/51cf912812eaabcbd95638f5e6332e6c11920d18))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump base64 from 0.22.1 to 0.23.1 ([#174](https://github.com/SpeedySpec/speedyspec-server/issues/174)) ([d6b9297](https://github.com/SpeedySpec/speedyspec-server/commit/d6b9297571fcf42baed5b7a91f0b257f22bfeff8))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-wp-db-php: 0.10.0</summary>

## [0.10.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-db-php-v0.9.1...speedyspec-wp-db-php-v0.10.0) (2026-12-22)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* port wpdb to Rust ([#13](https://github.com/SpeedySpec/speedyspec-server/issues/13)) ([1232e18](https://github.com/SpeedySpec/speedyspec-server/commit/1232e1849b61308d1b9794817a6d27681e8c03d0))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* the PostgreSQL engine ([#17](https://github.com/SpeedySpec/speedyspec-server/issues/17)) ([8ab56c8](https://github.com/SpeedySpec/speedyspec-server/commit/8ab56c8a4a6ec559c734b446ad836ffc17e3eabe))
* **wp-db:** wpdb's private methods native, and the query seam benches ([#280](https://github.com/SpeedySpec/speedyspec-server/issues/280)) ([e54cd97](https://github.com/SpeedySpec/speedyspec-server/commit/e54cd973618a274071f90a5c065cc84cdaa4dd9b))


### Bug Fixes

* **deps:** build on sha2 0.11, hmac 0.13 and redis 1.8 ([#130](https://github.com/SpeedySpec/speedyspec-server/issues/130)) ([defa7b2](https://github.com/SpeedySpec/speedyspec-server/commit/defa7b2e94489cc044fa8e3cf823b4b853bfcef6))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-wp-html: 0.3.0</summary>

## [0.3.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-html-v0.2.0...speedyspec-wp-html-v0.3.0) (2026-12-22)


### Features

* **wp-html:** WP_HTML_Decoder, WP_HTML_Doctype_Info and the HTML API's value classes native ([#294](https://github.com/SpeedySpec/speedyspec-server/issues/294)) ([74a6c0a](https://github.com/SpeedySpec/speedyspec-server/commit/74a6c0ae60c36e7f62464a06fb7e9808a9a9719b))
</details>

<details><summary>speedyspec-wp-html-php: 0.3.0</summary>

## [0.3.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-html-php-v0.2.0...speedyspec-wp-html-php-v0.3.0) (2026-12-22)


### Features

* **wp-html:** WP_HTML_Decoder, WP_HTML_Doctype_Info and the HTML API's value classes native ([#294](https://github.com/SpeedySpec/speedyspec-server/issues/294)) ([74a6c0a](https://github.com/SpeedySpec/speedyspec-server/commit/74a6c0ae60c36e7f62464a06fb7e9808a9a9719b))
</details>

<details><summary>speedyspec-wp-i18n: 0.7.0</summary>

## [0.7.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-i18n-v0.6.0...speedyspec-wp-i18n-v0.7.0) (2026-12-22)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* **i18n:** native Plural_Forms, PO and MO, translation file export ([#46](https://github.com/SpeedySpec/speedyspec-server/issues/46)) ([3e18c4b](https://github.com/SpeedySpec/speedyspec-server/commit/3e18c4b5b6ac99719c5ed8d994a9bb190930a033))
* **i18n:** native WP_Locale, locale switcher, script translations and schema translation ([#43](https://github.com/SpeedySpec/speedyspec-server/issues/43)) ([7645814](https://github.com/SpeedySpec/speedyspec-server/commit/76458141de66bf07bb9c40c29fb89f5ea2738e4d))
* **i18n:** port UTF-8 helpers and the translation core to Rust ([#40](https://github.com/SpeedySpec/speedyspec-server/issues/40)) ([a33c280](https://github.com/SpeedySpec/speedyspec-server/commit/a33c280aea95983fb42f767da042812523db7068))
* **i18n:** text domain loading and WP_Textdomain_Registry in Rust ([#293](https://github.com/SpeedySpec/speedyspec-server/issues/293)) ([8f56cc5](https://github.com/SpeedySpec/speedyspec-server/commit/8f56cc5dafc1f86be82383da6e823a14d62b711f))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Bug Fixes

* **release:** break the dev-dependency cycles release-please refuses ([#65](https://github.com/SpeedySpec/speedyspec-server/issues/65)) ([793d512](https://github.com/SpeedySpec/speedyspec-server/commit/793d5121b300d14a10962453e82c49e7a1d3041b))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-wp-i18n-php: 0.11.0</summary>

## [0.11.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-i18n-php-v0.10.0...speedyspec-wp-i18n-php-v0.11.0) (2026-12-22)


### Features

* **admin:** the admin API shell (ss-admin-api phase 2) ([#205](https://github.com/SpeedySpec/speedyspec-server/issues/205)) ([b5748d6](https://github.com/SpeedySpec/speedyspec-server/commit/b5748d630fcce9e09deb408136f618ad56584a23))
* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* **i18n:** native Plural_Forms, PO and MO, translation file export ([#46](https://github.com/SpeedySpec/speedyspec-server/issues/46)) ([3e18c4b](https://github.com/SpeedySpec/speedyspec-server/commit/3e18c4b5b6ac99719c5ed8d994a9bb190930a033))
* **i18n:** native WP_Locale, locale switcher, script translations and schema translation ([#43](https://github.com/SpeedySpec/speedyspec-server/issues/43)) ([7645814](https://github.com/SpeedySpec/speedyspec-server/commit/76458141de66bf07bb9c40c29fb89f5ea2738e4d))
* **i18n:** port UTF-8 helpers and the translation core to Rust ([#40](https://github.com/SpeedySpec/speedyspec-server/issues/40)) ([a33c280](https://github.com/SpeedySpec/speedyspec-server/commit/a33c280aea95983fb42f767da042812523db7068))
* **i18n:** text domain loading and WP_Textdomain_Registry in Rust ([#293](https://github.com/SpeedySpec/speedyspec-server/issues/293)) ([8f56cc5](https://github.com/SpeedySpec/speedyspec-server/commit/8f56cc5dafc1f86be82383da6e823a14d62b711f))
* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Bug Fixes

* **compat:** one release mirror that never writes through a link ([#103](https://github.com/SpeedySpec/speedyspec-server/issues/103)) ([0360bec](https://github.com/SpeedySpec/speedyspec-server/commit/0360bec85ddae1f7a8f543b1931d7a1e429e110c))
* **deps:** build on sha2 0.11, hmac 0.13 and redis 1.8 ([#130](https://github.com/SpeedySpec/speedyspec-server/issues/130)) ([defa7b2](https://github.com/SpeedySpec/speedyspec-server/commit/defa7b2e94489cc044fa8e3cf823b4b853bfcef6))
* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
* **wp-i18n:** wp_get_l10n_php_file_data() keeps no memory per call ([#304](https://github.com/SpeedySpec/speedyspec-server/issues/304)) ([dc85cd4](https://github.com/SpeedySpec/speedyspec-server/commit/dc85cd4e415b7f99f74ac7e60d7e88fb153ca23b))


### Performance Improvements

* **wp-i18n:** get_translations_for_domain() and is_textdomain_loaded() convert nothing ([#306](https://github.com/SpeedySpec/speedyspec-server/issues/306)) ([8fcf395](https://github.com/SpeedySpec/speedyspec-server/commit/8fcf395940d0e08414282e41b10498214a980c23))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-wp-i18n-tests: 0.1.10</summary>

### Dependencies


</details>

<details><summary>speedyspec-wp-media-php: 0.8.0</summary>

## [0.8.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-media-php-v0.7.0...speedyspec-wp-media-php-v0.8.0) (2026-12-22)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* **wp-media:** WordPress's audio and video metadata functions on FFmpeg (plan 3 of 5) ([#100](https://github.com/SpeedySpec/speedyspec-server/issues/100)) ([d310c7a](https://github.com/SpeedySpec/speedyspec-server/commit/d310c7a67914e110f38c9f5e38869a0c73b94574))
* **wp-media:** WordPress's image functions, with PHP's getimagesize() as the fast path (plan 4 of 5) ([#101](https://github.com/SpeedySpec/speedyspec-server/issues/101)) ([5e3871a](https://github.com/SpeedySpec/speedyspec-server/commit/5e3871a92151d1eccc68efad0b3813ff37bb4c78))
* **wp-media:** WordPress's MIME list widened to every format the reader reads, and content checks through it (plan 5 of 5) ([#108](https://github.com/SpeedySpec/speedyspec-server/issues/108)) ([c3dc4ae](https://github.com/SpeedySpec/speedyspec-server/commit/c3dc4ae41fa256b14bfa3ba9c2ae3dc0924d1f4e))


### Bug Fixes

* **compat:** one release mirror that never writes through a link ([#103](https://github.com/SpeedySpec/speedyspec-server/issues/103)) ([0360bec](https://github.com/SpeedySpec/speedyspec-server/commit/0360bec85ddae1f7a8f543b1931d7a1e429e110c))
* **deps:** build on sha2 0.11, hmac 0.13 and redis 1.8 ([#130](https://github.com/SpeedySpec/speedyspec-server/issues/130)) ([defa7b2](https://github.com/SpeedySpec/speedyspec-server/commit/defa7b2e94489cc044fa8e3cf823b4b853bfcef6))
* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
</details>

<details><summary>speedyspec-wp-meta-php: 0.8.0</summary>

## [0.8.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-meta-php-v0.7.2...speedyspec-wp-meta-php-v0.8.0) (2026-12-22)


### Features

* **meta:** the metadata use cases, lazy loader and native meta.php (phase 3, part 2) ([#131](https://github.com/SpeedySpec/speedyspec-server/issues/131)) ([43bb14a](https://github.com/SpeedySpec/speedyspec-server/commit/43bb14a3947d91f82af14a4c10070b91bcaffaf7))
* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* **posts:** reading posts wired (posts and meta, phase 4) ([#136](https://github.com/SpeedySpec/speedyspec-server/issues/136)) ([05887e8](https://github.com/SpeedySpec/speedyspec-server/commit/05887e84f175a7913f4297e998d20ec7564a2753))
* **posts:** writing posts wired (posts and meta, phase 5a) ([#144](https://github.com/SpeedySpec/speedyspec-server/issues/144)) ([3fbedbe](https://github.com/SpeedySpec/speedyspec-server/commit/3fbedbef3249505d0496aa3587525d2e4c194112))
* **query:** WP_Meta_Query, WP_Date_Query and get_meta_sql() native (WP_Query port, phase 1) ([#148](https://github.com/SpeedySpec/speedyspec-server/issues/148)) ([82f6539](https://github.com/SpeedySpec/speedyspec-server/commit/82f653953492d1986fc8ca0dcfea7bac39169fea))


### Bug Fixes

* **ci:** break the meta-php/query-php dev-dependency cycle that stops release-please ([#149](https://github.com/SpeedySpec/speedyspec-server/issues/149)) ([851a4dc](https://github.com/SpeedySpec/speedyspec-server/commit/851a4dc61fe8b323e727b7b8276d85a28b5441fd))
* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
</details>

<details><summary>speedyspec-wp-meta-sql: 0.8.0</summary>

## [0.8.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-meta-sql-v0.7.2...speedyspec-wp-meta-sql-v0.8.0) (2026-12-22)


### Features

* **meta:** the metadata use cases, lazy loader and native meta.php (phase 3, part 2) ([#131](https://github.com/SpeedySpec/speedyspec-server/issues/131)) ([43bb14a](https://github.com/SpeedySpec/speedyspec-server/commit/43bb14a3947d91f82af14a4c10070b91bcaffaf7))
* **meta:** wire WordPress's metadata API (posts and meta, phase 3) ([#129](https://github.com/SpeedySpec/speedyspec-server/issues/129)) ([b392cee](https://github.com/SpeedySpec/speedyspec-server/commit/b392cee78f5b7d0485bad852861f099cd725cf8f))
* **posts:** writing posts wired (posts and meta, phase 5a) ([#144](https://github.com/SpeedySpec/speedyspec-server/issues/144)) ([3fbedbe](https://github.com/SpeedySpec/speedyspec-server/commit/3fbedbef3249505d0496aa3587525d2e4c194112))
* **wp-meta:** the meta domain (posts and meta, phase 1) ([#115](https://github.com/SpeedySpec/speedyspec-server/issues/115)) ([e0841de](https://github.com/SpeedySpec/speedyspec-server/commit/e0841de5e3e69c9864f05c003977206f0570e6a5))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
</details>

<details><summary>speedyspec-wp-object-cache-php: 0.7.0</summary>

## [0.7.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-object-cache-php-v0.6.0...speedyspec-wp-object-cache-php-v0.7.0) (2026-12-22)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* the Caching Store and a native object cache ([#14](https://github.com/SpeedySpec/speedyspec-server/issues/14)) ([a151b7d](https://github.com/SpeedySpec/speedyspec-server/commit/a151b7d543fb5d1917173a3d8463c9e2237b86cc))


### Bug Fixes

* **deps:** build on sha2 0.11, hmac 0.13 and redis 1.8 ([#130](https://github.com/SpeedySpec/speedyspec-server/issues/130)) ([defa7b2](https://github.com/SpeedySpec/speedyspec-server/commit/defa7b2e94489cc044fa8e3cf823b4b853bfcef6))
* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-wp-options-php: 0.13.0</summary>

## [0.13.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-options-php-v0.12.2...speedyspec-wp-options-php-v0.13.0) (2026-12-22)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* persistent object cache, transients, network options and settings ([#19](https://github.com/SpeedySpec/speedyspec-server/issues/19)) ([0c9aa4d](https://github.com/SpeedySpec/speedyspec-server/commit/0c9aa4d3a4caa5b02efcc29e2069cfd4762d5f25))
* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* port wpdb to Rust ([#13](https://github.com/SpeedySpec/speedyspec-server/issues/13)) ([1232e18](https://github.com/SpeedySpec/speedyspec-server/commit/1232e1849b61308d1b9794817a6d27681e8c03d0))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* the Secrets API ([#178](https://github.com/SpeedySpec/speedyspec-server/issues/178)) ([29f892c](https://github.com/SpeedySpec/speedyspec-server/commit/29f892c70f305178718f69333d776c0b2de29678))


### Bug Fixes

* **compat:** one release mirror that never writes through a link ([#103](https://github.com/SpeedySpec/speedyspec-server/issues/103)) ([0360bec](https://github.com/SpeedySpec/speedyspec-server/commit/0360bec85ddae1f7a8f543b1931d7a1e429e110c))
* **deps:** build on sha2 0.11, hmac 0.13 and redis 1.8 ([#130](https://github.com/SpeedySpec/speedyspec-server/issues/130)) ([defa7b2](https://github.com/SpeedySpec/speedyspec-server/commit/defa7b2e94489cc044fa8e3cf823b4b853bfcef6))
* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
* the data-and-options port's priority deferred findings ([#25](https://github.com/SpeedySpec/speedyspec-server/issues/25)) ([e419caf](https://github.com/SpeedySpec/speedyspec-server/commit/e419cafab065729c1399298d6b1a8791b5ce9016))
* **wpdb:** keep the Rust-only statement filter away from `all` callbacks ([#157](https://github.com/SpeedySpec/speedyspec-server/issues/157)) ([3b5144c](https://github.com/SpeedySpec/speedyspec-server/commit/3b5144c513db571b90e849b6c6e7c055c9b00658))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-wp-options-sql: 0.13.0</summary>

## [0.13.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-options-sql-v0.12.2...speedyspec-wp-options-sql-v0.13.0) (2026-12-22)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* persistent object cache, transients, network options and settings ([#19](https://github.com/SpeedySpec/speedyspec-server/issues/19)) ([0c9aa4d](https://github.com/SpeedySpec/speedyspec-server/commit/0c9aa4d3a4caa5b02efcc29e2069cfd4762d5f25))
* port wpdb to Rust ([#13](https://github.com/SpeedySpec/speedyspec-server/issues/13)) ([1232e18](https://github.com/SpeedySpec/speedyspec-server/commit/1232e1849b61308d1b9794817a6d27681e8c03d0))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* the Secrets API ([#178](https://github.com/SpeedySpec/speedyspec-server/issues/178)) ([29f892c](https://github.com/SpeedySpec/speedyspec-server/commit/29f892c70f305178718f69333d776c0b2de29678))
* **wp-cron:** WordPress's cron scheduling API in Rust, every write a compare-and-swap ([#86](https://github.com/SpeedySpec/speedyspec-server/issues/86)) ([97fdc98](https://github.com/SpeedySpec/speedyspec-server/commit/97fdc98fd55444b5036e23f2b4301231ac4f260c))


### Bug Fixes

* **options:** compare-and-swap without MD5(), which MySQL 9 lacks ([#150](https://github.com/SpeedySpec/speedyspec-server/issues/150)) ([962b5b2](https://github.com/SpeedySpec/speedyspec-server/commit/962b5b2e29cebc23ceb77cd5dba8f23d71fa6c9a))
* **options:** statements match WordPress's text ([#177](https://github.com/SpeedySpec/speedyspec-server/issues/177)) ([4f7d3f0](https://github.com/SpeedySpec/speedyspec-server/commit/4f7d3f0590223ce60392f10bcd984efb4761be41))
* the data-and-options port's priority deferred findings ([#25](https://github.com/SpeedySpec/speedyspec-server/issues/25)) ([e419caf](https://github.com/SpeedySpec/speedyspec-server/commit/e419cafab065729c1399298d6b1a8791b5ce9016))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-wp-password-php: 0.8.0</summary>

## [0.8.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-password-php-v0.7.0...speedyspec-wp-password-php-v0.8.0) (2026-12-22)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* WordPress's password hashing in Rust, argon2id by default, pluggables as container ports ([#77](https://github.com/SpeedySpec/speedyspec-server/issues/77)) ([19e900e](https://github.com/SpeedySpec/speedyspec-server/commit/19e900efab08ceb1d210ebb2d2d5a917d97fc3e4))


### Bug Fixes

* **deps:** build on sha2 0.11, hmac 0.13 and redis 1.8 ([#130](https://github.com/SpeedySpec/speedyspec-server/issues/130)) ([defa7b2](https://github.com/SpeedySpec/speedyspec-server/commit/defa7b2e94489cc044fa8e3cf823b4b853bfcef6))
* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
* **wp-hooks-php:** the Hook API area no longer keeps its container alive ([#90](https://github.com/SpeedySpec/speedyspec-server/issues/90)) ([380685b](https://github.com/SpeedySpec/speedyspec-server/commit/380685b3419e5e0714db27e49079e43147982633))
* **wp-password:** the password port's deferred review minors, and per-site cost ceilings ([#83](https://github.com/SpeedySpec/speedyspec-server/issues/83)) ([93e64f5](https://github.com/SpeedySpec/speedyspec-server/commit/93e64f5fdeca54f953aeb04b39cf13cc63feb3ab))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
</details>

<details><summary>speedyspec-wp-plugins-php: 0.6.0</summary>

## [0.6.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-plugins-php-v0.5.0...speedyspec-wp-plugins-php-v0.6.0) (2026-12-22)


### Features

* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* **php:** WordPress-named natives declare WordPress's parameters, so named arguments work ([#298](https://github.com/SpeedySpec/speedyspec-server/issues/298)) ([053aa12](https://github.com/SpeedySpec/speedyspec-server/commit/053aa1259b9a7d2f3cea03e42f548fd831fcb320))
* **wp-plugins:** native activation and the bound plugin API ([#272](https://github.com/SpeedySpec/speedyspec-server/issues/272)) ([7781ef5](https://github.com/SpeedySpec/speedyspec-server/commit/7781ef543dbdc8fa23a4f987664d337ba8a50368))
* **wp-plugins:** native plugin headers and paths ([#267](https://github.com/SpeedySpec/speedyspec-server/issues/267)) ([fe74786](https://github.com/SpeedySpec/speedyspec-server/commit/fe747864bfc0f8c9a0e4da47825ff620acb256fe))
* **wp-plugins:** native plugin reads ([#268](https://github.com/SpeedySpec/speedyspec-server/issues/268)) ([f7e0abd](https://github.com/SpeedySpec/speedyspec-server/commit/f7e0abd2ad4026e6566a019133912a1a5de17ce8))
</details>

<details><summary>speedyspec-wp-posts: 0.7.0</summary>

## [0.7.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-posts-v0.6.0...speedyspec-wp-posts-v0.7.0) (2026-12-22)


### Features

* **posts:** deleting, trashing and publishing posts (posts and meta, phase 5b) ([#145](https://github.com/SpeedySpec/speedyspec-server/issues/145)) ([057f399](https://github.com/SpeedySpec/speedyspec-server/commit/057f3991ff67fba7afeeebd99c00a0678ee48a62))
* **posts:** reading posts wired (posts and meta, phase 4) ([#136](https://github.com/SpeedySpec/speedyspec-server/issues/136)) ([05887e8](https://github.com/SpeedySpec/speedyspec-server/commit/05887e84f175a7913f4297e998d20ec7564a2753))
* **posts:** writing posts wired (posts and meta, phase 5a) ([#144](https://github.com/SpeedySpec/speedyspec-server/issues/144)) ([3fbedbe](https://github.com/SpeedySpec/speedyspec-server/commit/3fbedbef3249505d0496aa3587525d2e4c194112))
* **wp-posts:** attachments, thumbnails, post terms and post formats native; post.php ported ([#305](https://github.com/SpeedySpec/speedyspec-server/issues/305)) ([baa1e79](https://github.com/SpeedySpec/speedyspec-server/commit/baa1e797a80b266d424fefb7066e13f18680d31c))
* **wp-posts:** post types and statuses (posts and meta, phase 2a) ([#116](https://github.com/SpeedySpec/speedyspec-server/issues/116)) ([4d01c9e](https://github.com/SpeedySpec/speedyspec-server/commit/4d01c9e7b3e1338753f29e5f4a1e0d410e1742a7))
* **wp-posts:** the post entity, dates, slugs and hierarchy (posts and meta, phase 2b) ([#118](https://github.com/SpeedySpec/speedyspec-server/issues/118)) ([ff80ae4](https://github.com/SpeedySpec/speedyspec-server/commit/ff80ae4582f862f196eea3315f2b96bb25bc869a))
* **wp-posts:** WP_Post, WP_Post_Type and post.php's simple remainder native ([#286](https://github.com/SpeedySpec/speedyspec-server/issues/286)) ([e0a003f](https://github.com/SpeedySpec/speedyspec-server/commit/e0a003f0ed63e1a8efa7046f690e7b744e55d091))


### Code Refactoring

* **options:** other seams call the options contracts ([#143](https://github.com/SpeedySpec/speedyspec-server/issues/143)) ([fa4251f](https://github.com/SpeedySpec/speedyspec-server/commit/fa4251f389d53cb190409f0518b5b0114030fab1))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
</details>

<details><summary>speedyspec-wp-posts-memory: 0.6.0</summary>

## [0.6.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-posts-memory-v0.5.0...speedyspec-wp-posts-memory-v0.6.0) (2026-12-22)


### Features

* **wp-posts:** attachments, thumbnails, post terms and post formats native; post.php ported ([#305](https://github.com/SpeedySpec/speedyspec-server/issues/305)) ([baa1e79](https://github.com/SpeedySpec/speedyspec-server/commit/baa1e797a80b266d424fefb7066e13f18680d31c))
</details>

<details><summary>speedyspec-wp-posts-php: 0.12.0</summary>

## [0.12.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-posts-php-v0.11.0...speedyspec-wp-posts-php-v0.12.0) (2026-12-22)


### Features

* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* **posts:** deleting, trashing and publishing posts (posts and meta, phase 5b) ([#145](https://github.com/SpeedySpec/speedyspec-server/issues/145)) ([057f399](https://github.com/SpeedySpec/speedyspec-server/commit/057f3991ff67fba7afeeebd99c00a0678ee48a62))
* **posts:** reading posts wired (posts and meta, phase 4) ([#136](https://github.com/SpeedySpec/speedyspec-server/issues/136)) ([05887e8](https://github.com/SpeedySpec/speedyspec-server/commit/05887e84f175a7913f4297e998d20ec7564a2753))
* **posts:** writing posts wired (posts and meta, phase 5a) ([#144](https://github.com/SpeedySpec/speedyspec-server/issues/144)) ([3fbedbe](https://github.com/SpeedySpec/speedyspec-server/commit/3fbedbef3249505d0496aa3587525d2e4c194112))
* **query-php:** a native PostQuery, bound where posts asks for one ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query-php:** every worker declares WP_Query and query.php ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query-php:** WP_Query's loop, conditional and query.php natives, with masked reads ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** get_posts(), get_children(), get_pages() and wp_get_recent_posts() in Rust ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** the loop, postdata and the conditionals in Rust ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** the random-content functions in Rust ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** wp_old_slug_redirect() in Rust ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **runtime:** workers bind the native PostQuery and declare WP_Query ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **wp-posts:** attachments, thumbnails, post terms and post formats native; post.php ported ([#305](https://github.com/SpeedySpec/speedyspec-server/issues/305)) ([baa1e79](https://github.com/SpeedySpec/speedyspec-server/commit/baa1e797a80b266d424fefb7066e13f18680d31c))
* **wp-posts:** WP_Post, WP_Post_Type and post.php's simple remainder native ([#286](https://github.com/SpeedySpec/speedyspec-server/issues/286)) ([e0a003f](https://github.com/SpeedySpec/speedyspec-server/commit/e0a003f0ed63e1a8efa7046f690e7b744e55d091))


### Bug Fixes

* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
* **query-php:** guarded QUERY_LOOP/QUERY_CONDITIONALS bindings, RC2's dispatch and TypeErrors, failed read-backs ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query-php:** serialize() of plain values as PHP holds them ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** an ArrayAccess query and posts list work as in PHP ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** dispatch the global get_queried_object_id() on $wp_query ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** get_results() of an empty request answers null, as wpdb does ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** old-slug and random-content details folded from review ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** the random pool's first lookup uses the request it escaped ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))


### Performance Improvements

* **posts:** wp_insert_post bench, and a faster get_post_types()/get_post_stati() (posts and meta, phase 5) ([#147](https://github.com/SpeedySpec/speedyspec-server/issues/147)) ([de52062](https://github.com/SpeedySpec/speedyspec-server/commit/de520625b6ba0ba70d4df4c9263f89a3864b351b))


### Code Refactoring

* **options:** other seams call the options contracts ([#143](https://github.com/SpeedySpec/speedyspec-server/issues/143)) ([fa4251f](https://github.com/SpeedySpec/speedyspec-server/commit/fa4251f389d53cb190409f0518b5b0114030fab1))
</details>

<details><summary>speedyspec-wp-posts-sql: 0.7.0</summary>

## [0.7.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-posts-sql-v0.6.2...speedyspec-wp-posts-sql-v0.7.0) (2026-12-22)


### Features

* **posts:** reading posts wired (posts and meta, phase 4) ([#136](https://github.com/SpeedySpec/speedyspec-server/issues/136)) ([05887e8](https://github.com/SpeedySpec/speedyspec-server/commit/05887e84f175a7913f4297e998d20ec7564a2753))
* **posts:** writing posts wired (posts and meta, phase 5a) ([#144](https://github.com/SpeedySpec/speedyspec-server/issues/144)) ([3fbedbe](https://github.com/SpeedySpec/speedyspec-server/commit/3fbedbef3249505d0496aa3587525d2e4c194112))
* **wp-posts:** attachments, thumbnails, post terms and post formats native; post.php ported ([#305](https://github.com/SpeedySpec/speedyspec-server/issues/305)) ([baa1e79](https://github.com/SpeedySpec/speedyspec-server/commit/baa1e797a80b266d424fefb7066e13f18680d31c))
* **wp-posts:** the post entity, dates, slugs and hierarchy (posts and meta, phase 2b) ([#118](https://github.com/SpeedySpec/speedyspec-server/issues/118)) ([ff80ae4](https://github.com/SpeedySpec/speedyspec-server/commit/ff80ae4582f862f196eea3315f2b96bb25bc869a))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
</details>

<details><summary>speedyspec-wp-posts-tests: 0.1.7</summary>

### Dependencies


</details>

<details><summary>speedyspec-wp-query: 0.9.0</summary>

## [0.9.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-query-v0.8.0...speedyspec-wp-query-v0.9.0) (2026-12-22)


### Features

* **query-php:** a native PostQuery, bound where posts asks for one ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query-php:** every worker declares WP_Query and query.php ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query-php:** WP_Query's loop, conditional and query.php natives, with masked reads ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** get_posts(), get_children(), get_pages() and wp_get_recent_posts() in Rust ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** the loop, postdata and the conditionals in Rust ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** the random-content functions in Rust ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** WP_Meta_Query, WP_Date_Query and get_meta_sql() native (WP_Query port, phase 1) ([#148](https://github.com/SpeedySpec/speedyspec-server/issues/148)) ([82f6539](https://github.com/SpeedySpec/speedyspec-server/commit/82f653953492d1986fc8ca0dcfea7bac39169fea))
* **query:** wp_old_slug_redirect() in Rust ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **runtime:** workers bind the native PostQuery and declare WP_Query ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **wp-posts:** WP_Post, WP_Post_Type and post.php's simple remainder native ([#286](https://github.com/SpeedySpec/speedyspec-server/issues/286)) ([e0a003f](https://github.com/SpeedySpec/speedyspec-server/commit/e0a003f0ed63e1a8efa7046f690e7b744e55d091))


### Bug Fixes

* **query-php:** guarded QUERY_LOOP/QUERY_CONDITIONALS bindings, RC2's dispatch and TypeErrors, failed read-backs ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query-php:** serialize() of plain values as PHP holds them ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** an ArrayAccess query and posts list work as in PHP ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** dispatch the global get_queried_object_id() on $wp_query ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** get_results() of an empty request answers null, as wpdb does ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** old-slug and random-content details folded from review ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** the random pool's first lookup uses the request it escaped ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
</details>

<details><summary>speedyspec-wp-query-php: 0.13.0</summary>

## [0.13.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-query-php-v0.12.0...speedyspec-wp-query-php-v0.13.0) (2026-12-22)


### Features

* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* **query-php:** a native PostQuery, bound where posts asks for one ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query-php:** every worker declares WP_Query and query.php ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query-php:** WP_Query's loop, conditional and query.php natives, with masked reads ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** get_posts(), get_children(), get_pages() and wp_get_recent_posts() in Rust ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** the loop, postdata and the conditionals in Rust ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** the random-content functions in Rust ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** WP_Meta_Query, WP_Date_Query and get_meta_sql() native (WP_Query port, phase 1) ([#148](https://github.com/SpeedySpec/speedyspec-server/issues/148)) ([82f6539](https://github.com/SpeedySpec/speedyspec-server/commit/82f653953492d1986fc8ca0dcfea7bac39169fea))
* **query:** wp_old_slug_redirect() in Rust ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **runtime:** workers bind the native PostQuery and declare WP_Query ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **wp-db:** wpdb's private methods native, and the query seam benches ([#280](https://github.com/SpeedySpec/speedyspec-server/issues/280)) ([e54cd97](https://github.com/SpeedySpec/speedyspec-server/commit/e54cd973618a274071f90a5c065cc84cdaa4dd9b))
* **wp-posts:** WP_Post, WP_Post_Type and post.php's simple remainder native ([#286](https://github.com/SpeedySpec/speedyspec-server/issues/286)) ([e0a003f](https://github.com/SpeedySpec/speedyspec-server/commit/e0a003f0ed63e1a8efa7046f690e7b744e55d091))


### Bug Fixes

* **ci:** break the meta-php/query-php dev-dependency cycle that stops release-please ([#149](https://github.com/SpeedySpec/speedyspec-server/issues/149)) ([851a4dc](https://github.com/SpeedySpec/speedyspec-server/commit/851a4dc61fe8b323e727b7b8276d85a28b5441fd))
* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
* **query-php:** guarded QUERY_LOOP/QUERY_CONDITIONALS bindings, RC2's dispatch and TypeErrors, failed read-backs ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query-php:** serialize() of plain values as PHP holds them ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** an ArrayAccess query and posts list work as in PHP ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** dispatch the global get_queried_object_id() on $wp_query ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** get_results() of an empty request answers null, as wpdb does ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** old-slug and random-content details folded from review ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** the random pool's first lookup uses the request it escaped ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
</details>

<details><summary>speedyspec-wp-rewrite: 0.6.0</summary>

## [0.6.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-rewrite-v0.5.0...speedyspec-wp-rewrite-v0.6.0) (2026-12-22)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* **routing:** HTTP messages, a router, and WP_Rewrite in Rust ([#42](https://github.com/SpeedySpec/speedyspec-server/issues/42)) ([11473e7](https://github.com/SpeedySpec/speedyspec-server/commit/11473e7cb06b1ad60a9449d8072befa91bd212aa))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* **wp-rewrite:** route phase 1  rewrite core native ([#295](https://github.com/SpeedySpec/speedyspec-server/issues/295)) ([8d502a3](https://github.com/SpeedySpec/speedyspec-server/commit/8d502a3f8ffadf883439294c47758e7a5f2d8e9c))


### Bug Fixes

* **routing:** match WordPress in six places the rewrite port differed ([#45](https://github.com/SpeedySpec/speedyspec-server/issues/45)) ([4cb7726](https://github.com/SpeedySpec/speedyspec-server/commit/4cb7726a86ea4fd8a3125b0a823ad25d5424a702))
* **routing:** robustness fixes from the routing review ([#47](https://github.com/SpeedySpec/speedyspec-server/issues/47)) ([8653ba4](https://github.com/SpeedySpec/speedyspec-server/commit/8653ba4f63c5102720b10ac207ceb2f3158c22d2))


### Code Refactoring

* **options:** other seams call the options contracts ([#143](https://github.com/SpeedySpec/speedyspec-server/issues/143)) ([fa4251f](https://github.com/SpeedySpec/speedyspec-server/commit/fa4251f389d53cb190409f0518b5b0114030fab1))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-wp-rewrite-php: 0.7.0</summary>

## [0.7.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-rewrite-php-v0.6.0...speedyspec-wp-rewrite-php-v0.7.0) (2026-12-22)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* **php:** WordPress-named natives declare WordPress's parameters, so named arguments work ([#298](https://github.com/SpeedySpec/speedyspec-server/issues/298)) ([053aa12](https://github.com/SpeedySpec/speedyspec-server/commit/053aa1259b9a7d2f3cea03e42f548fd831fcb320))
* **routing:** HTTP messages, a router, and WP_Rewrite in Rust ([#42](https://github.com/SpeedySpec/speedyspec-server/issues/42)) ([11473e7](https://github.com/SpeedySpec/speedyspec-server/commit/11473e7cb06b1ad60a9449d8072befa91bd212aa))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* **wp-rewrite:** route phase 1  rewrite core native ([#295](https://github.com/SpeedySpec/speedyspec-server/issues/295)) ([8d502a3](https://github.com/SpeedySpec/speedyspec-server/commit/8d502a3f8ffadf883439294c47758e7a5f2d8e9c))


### Bug Fixes

* **deps:** build on sha2 0.11, hmac 0.13 and redis 1.8 ([#130](https://github.com/SpeedySpec/speedyspec-server/issues/130)) ([defa7b2](https://github.com/SpeedySpec/speedyspec-server/commit/defa7b2e94489cc044fa8e3cf823b4b853bfcef6))
* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
* **routing:** match WordPress in six places the rewrite port differed ([#45](https://github.com/SpeedySpec/speedyspec-server/issues/45)) ([4cb7726](https://github.com/SpeedySpec/speedyspec-server/commit/4cb7726a86ea4fd8a3125b0a823ad25d5424a702))
* **routing:** robustness fixes from the routing review ([#47](https://github.com/SpeedySpec/speedyspec-server/issues/47)) ([8653ba4](https://github.com/SpeedySpec/speedyspec-server/commit/8653ba4f63c5102720b10ac207ceb2f3158c22d2))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-wp-settings: 0.4.0</summary>

## [0.4.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-settings-v0.3.2...speedyspec-wp-settings-v0.4.0) (2026-12-22)


### Features

* **admin:** the settings screens in wp-admin/v1 ([#227](https://github.com/SpeedySpec/speedyspec-server/issues/227)) ([5031f96](https://github.com/SpeedySpec/speedyspec-server/commit/5031f96be0ab757a5b841f7b350518a8fde71675))
</details>

<details><summary>speedyspec-wp-settings-php: 0.5.0</summary>

## [0.5.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-settings-php-v0.4.0...speedyspec-wp-settings-php-v0.5.0) (2026-12-22)


### Features

* **admin:** the settings screens in wp-admin/v1 ([#227](https://github.com/SpeedySpec/speedyspec-server/issues/227)) ([5031f96](https://github.com/SpeedySpec/speedyspec-server/commit/5031f96be0ab757a5b841f7b350518a8fde71675))
* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* **php:** WordPress-named natives declare WordPress's parameters, so named arguments work ([#298](https://github.com/SpeedySpec/speedyspec-server/issues/298)) ([053aa12](https://github.com/SpeedySpec/speedyspec-server/commit/053aa1259b9a7d2f3cea03e42f548fd831fcb320))
</details>

<details><summary>speedyspec-wp-taxonomy-php: 0.7.0</summary>

## [0.7.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-taxonomy-php-v0.6.2...speedyspec-wp-taxonomy-php-v0.7.0) (2026-12-22)


### Features

* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* **taxonomy:** WP_Taxonomy and the taxonomy registry native (taxonomy port, phase 1) ([#156](https://github.com/SpeedySpec/speedyspec-server/issues/156)) ([bd5d107](https://github.com/SpeedySpec/speedyspec-server/commit/bd5d107c0eb19ea79985663c7ff5e41d8d033bb9))


### Bug Fixes

* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
</details>

<details><summary>speedyspec-wp-text: 0.5.0</summary>

## [0.5.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-text-v0.4.2...speedyspec-wp-text-v0.5.0) (2026-12-22)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* **wp-posts:** the post entity, dates, slugs and hierarchy (posts and meta, phase 2b) ([#118](https://github.com/SpeedySpec/speedyspec-server/issues/118)) ([ff80ae4](https://github.com/SpeedySpec/speedyspec-server/commit/ff80ae4582f862f196eea3315f2b96bb25bc869a))
* **wp-text-php:** formatting's callbacks added by name run as Rust callbacks ([#79](https://github.com/SpeedySpec/speedyspec-server/issues/79)) ([f28982b](https://github.com/SpeedySpec/speedyspec-server/commit/f28982b70ecc9d5d1b14e59af0571f729a6ab8de))
* **wp-text-php:** formatting's functions as native PHP functions ([#68](https://github.com/SpeedySpec/speedyspec-server/issues/68)) ([2a02b10](https://github.com/SpeedySpec/speedyspec-server/commit/2a02b10464712f4eb34564b71891c7fc44497652))
* **wp-text:** content filters in Rust: wptexturize, wpautop and the rest, byte for byte, behind TextApi ([#48](https://github.com/SpeedySpec/speedyspec-server/issues/48)) ([c91aeeb](https://github.com/SpeedySpec/speedyspec-server/commit/c91aeebd9df5478f700e60c500c426afbed6dc16))
* **wp-text:** sanitizers, esc_url, make_clickable and convert_smilies in Rust, byte for byte, behind TextApi ([#59](https://github.com/SpeedySpec/speedyspec-server/issues/59)) ([0c54122](https://github.com/SpeedySpec/speedyspec-server/commit/0c541220a1054f72102971d6e538a7602b11eda1))
* **wp-text:** text-escape, part 2: _wp_specialchars, wp_check_invalid_utf8, esc_xml and EscapeApi ([#54](https://github.com/SpeedySpec/speedyspec-server/issues/54)) ([83597a7](https://github.com/SpeedySpec/speedyspec-server/commit/83597a71b49a028209b041f458caeb16b4a06a48))


### Bug Fixes

* **text:** esc_url returns an empty URL before clean_url ([#282](https://github.com/SpeedySpec/speedyspec-server/issues/282)) ([b328147](https://github.com/SpeedySpec/speedyspec-server/commit/b3281471ccbd3b55b1a5dc5d70e1e6437406bbf4))
* **wp-text:** leave a trailing unclosed `<` piece's smileys alone ([#69](https://github.com/SpeedySpec/speedyspec-server/issues/69)) ([20c8af2](https://github.com/SpeedySpec/speedyspec-server/commit/20c8af2b17ce00d96253c43364e4522c192a94ef))
* **wp-text:** link the Rust PCRE2 next to the static PHP's without sharing internals ([#60](https://github.com/SpeedySpec/speedyspec-server/issues/60)) ([d0091c5](https://github.com/SpeedySpec/speedyspec-server/commit/d0091c5ebc760f7cc58cbee6edf6ad2ba9efe214))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump criterion from 0.5.1 to 0.8.2 ([#125](https://github.com/SpeedySpec/speedyspec-server/issues/125)) ([19bc660](https://github.com/SpeedySpec/speedyspec-server/commit/19bc6609bb58a4179c7b77e787f11cfe6ce10da8))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-wp-text-diff-php: 0.7.0</summary>

## [0.7.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-text-diff-php-v0.6.0...speedyspec-wp-text-diff-php-v0.7.0) (2026-12-22)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* wp_text_diff() as a container port PHP can rebind ([#85](https://github.com/SpeedySpec/speedyspec-server/issues/85)) ([a71720d](https://github.com/SpeedySpec/speedyspec-server/commit/a71720d0b1061e490e399602724867c70496f002))
* **wp-text-diff:** wp_text_diff() in Rust, byte for byte, as a native PHP function ([#32](https://github.com/SpeedySpec/speedyspec-server/issues/32)) ([31262be](https://github.com/SpeedySpec/speedyspec-server/commit/31262bee34bb71b3a398b29dbef19c039f26517a))


### Bug Fixes

* **deps:** build on sha2 0.11, hmac 0.13 and redis 1.8 ([#130](https://github.com/SpeedySpec/speedyspec-server/issues/130)) ([defa7b2](https://github.com/SpeedySpec/speedyspec-server/commit/defa7b2e94489cc044fa8e3cf823b4b853bfcef6))
* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))


### Performance Improvements

* **wp-text-diff:** normalize whitespace in Rust, not in the PHP facade ([#56](https://github.com/SpeedySpec/speedyspec-server/issues/56)) ([b228bab](https://github.com/SpeedySpec/speedyspec-server/commit/b228bab06056d53066a81e2a1ec397636a4b52e5))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump base64 from 0.22.1 to 0.23.1 ([#174](https://github.com/SpeedySpec/speedyspec-server/issues/174)) ([d6b9297](https://github.com/SpeedySpec/speedyspec-server/commit/d6b9297571fcf42baed5b7a91f0b257f22bfeff8))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-wp-text-escape: 0.8.0</summary>

## [0.8.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-text-escape-v0.7.1...speedyspec-wp-text-escape-v0.8.0) (2026-12-22)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* **wp-text-php:** formatting's functions as native PHP functions ([#68](https://github.com/SpeedySpec/speedyspec-server/issues/68)) ([2a02b10](https://github.com/SpeedySpec/speedyspec-server/commit/2a02b10464712f4eb34564b71891c7fc44497652))
* **wp-text:** content filters in Rust: wptexturize, wpautop and the rest, byte for byte, behind TextApi ([#48](https://github.com/SpeedySpec/speedyspec-server/issues/48)) ([c91aeeb](https://github.com/SpeedySpec/speedyspec-server/commit/c91aeebd9df5478f700e60c500c426afbed6dc16))
* **wp-text:** sanitizers, esc_url, make_clickable and convert_smilies in Rust, byte for byte, behind TextApi ([#59](https://github.com/SpeedySpec/speedyspec-server/issues/59)) ([0c54122](https://github.com/SpeedySpec/speedyspec-server/commit/0c541220a1054f72102971d6e538a7602b11eda1))
* **wp-text:** text-escape, part 1: htmlspecialchars, decode, slashing, tag_escape, esc_js quoting, htmlentities2 ([#38](https://github.com/SpeedySpec/speedyspec-server/issues/38)) ([a92a9cb](https://github.com/SpeedySpec/speedyspec-server/commit/a92a9cb8de293909fc53daff04823f82f1d967a0))
* **wp-text:** text-escape, part 2: _wp_specialchars, wp_check_invalid_utf8, esc_xml and EscapeApi ([#54](https://github.com/SpeedySpec/speedyspec-server/issues/54)) ([83597a7](https://github.com/SpeedySpec/speedyspec-server/commit/83597a71b49a028209b041f458caeb16b4a06a48))


### Bug Fixes

* **text:** htmlspecialchars validates the East Asian multibyte charsets as PHP does ([#285](https://github.com/SpeedySpec/speedyspec-server/issues/285)) ([796fa2f](https://github.com/SpeedySpec/speedyspec-server/commit/796fa2f7ca447795c992329dc8939275096eab18))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump criterion from 0.5.1 to 0.8.2 ([#125](https://github.com/SpeedySpec/speedyspec-server/issues/125)) ([19bc660](https://github.com/SpeedySpec/speedyspec-server/commit/19bc6609bb58a4179c7b77e787f11cfe6ce10da8))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-wp-text-php: 0.8.0</summary>

## [0.8.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-text-php-v0.7.0...speedyspec-wp-text-php-v0.8.0) (2026-12-22)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* **php:** WordPress-named natives declare WordPress's parameters, so named arguments work ([#298](https://github.com/SpeedySpec/speedyspec-server/issues/298)) ([053aa12](https://github.com/SpeedySpec/speedyspec-server/commit/053aa1259b9a7d2f3cea03e42f548fd831fcb320))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* **text:** the PHP benchmarks write a JSON report ([#281](https://github.com/SpeedySpec/speedyspec-server/issues/281)) ([498a8ce](https://github.com/SpeedySpec/speedyspec-server/commit/498a8ce5a04df7509ad208774bd529ae57124bfb))
* **wp-posts:** the post entity, dates, slugs and hierarchy (posts and meta, phase 2b) ([#118](https://github.com/SpeedySpec/speedyspec-server/issues/118)) ([ff80ae4](https://github.com/SpeedySpec/speedyspec-server/commit/ff80ae4582f862f196eea3315f2b96bb25bc869a))
* **wp-text-php:** formatting's callbacks added by name run as Rust callbacks ([#79](https://github.com/SpeedySpec/speedyspec-server/issues/79)) ([f28982b](https://github.com/SpeedySpec/speedyspec-server/commit/f28982b70ecc9d5d1b14e59af0571f729a6ab8de))
* **wp-text-php:** formatting's functions as native PHP functions ([#68](https://github.com/SpeedySpec/speedyspec-server/issues/68)) ([2a02b10](https://github.com/SpeedySpec/speedyspec-server/commit/2a02b10464712f4eb34564b71891c7fc44497652))


### Bug Fixes

* **compat:** one release mirror that never writes through a link ([#103](https://github.com/SpeedySpec/speedyspec-server/issues/103)) ([0360bec](https://github.com/SpeedySpec/speedyspec-server/commit/0360bec85ddae1f7a8f543b1931d7a1e429e110c))
* **deps:** build on sha2 0.11, hmac 0.13 and redis 1.8 ([#130](https://github.com/SpeedySpec/speedyspec-server/issues/130)) ([defa7b2](https://github.com/SpeedySpec/speedyspec-server/commit/defa7b2e94489cc044fa8e3cf823b4b853bfcef6))
* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
</details>

<details><summary>speedyspec-wp-theme-json: 0.6.0</summary>

## [0.6.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-theme-json-v0.5.2...speedyspec-wp-theme-json-v0.6.0) (2026-12-22)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* **runtime:** every worker declares the text, content and transport ports ([#146](https://github.com/SpeedySpec/speedyspec-server/issues/146)) ([5160bd6](https://github.com/SpeedySpec/speedyspec-server/commit/5160bd66884d706942ec4fdb5ef71cdd028fa03e))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* **theme-json:** model and data (plan 1 of 4) ([#71](https://github.com/SpeedySpec/speedyspec-server/issues/71)) ([cd9b7d8](https://github.com/SpeedySpec/speedyspec-server/commit/cd9b7d83fa4b1392829c8c3ebb48a635e1cf2554))
* **theme-json:** resolver and global styles (plan 4 of 4) ([#91](https://github.com/SpeedySpec/speedyspec-server/issues/91)) ([bbd4c1b](https://github.com/SpeedySpec/speedyspec-server/commit/bbd4c1be590f7098245e0e9cf254c995c199e3aa))
* **theme-json:** security, duotone and variables (plan 3 of 4) ([#82](https://github.com/SpeedySpec/speedyspec-server/issues/82)) ([de77f9b](https://github.com/SpeedySpec/speedyspec-server/commit/de77f9b23cedc05660b91fc46d52fdf261d78f76))
* **theme-json:** stylesheet (plan 2 of 4) ([#75](https://github.com/SpeedySpec/speedyspec-server/issues/75)) ([3381213](https://github.com/SpeedySpec/speedyspec-server/commit/338121359b5e3c796879121823a00587f9996579))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump criterion from 0.5.1 to 0.8.2 ([#125](https://github.com/SpeedySpec/speedyspec-server/issues/125)) ([19bc660](https://github.com/SpeedySpec/speedyspec-server/commit/19bc6609bb58a4179c7b77e787f11cfe6ce10da8))
* **deps:** bump fancy-regex from 0.20.2 to 0.21.0 ([#254](https://github.com/SpeedySpec/speedyspec-server/issues/254)) ([0371f28](https://github.com/SpeedySpec/speedyspec-server/commit/0371f28e0cf8e542a03b7862cacdb4fde8c67c2b))
</details>

<details><summary>speedyspec-wp-theme-json-php: 0.8.0</summary>

## [0.8.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-theme-json-php-v0.7.0...speedyspec-wp-theme-json-php-v0.8.0) (2026-12-22)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* **runtime:** every worker declares the text, content and transport ports ([#146](https://github.com/SpeedySpec/speedyspec-server/issues/146)) ([5160bd6](https://github.com/SpeedySpec/speedyspec-server/commit/5160bd66884d706942ec4fdb5ef71cdd028fa03e))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* **theme-json:** model and data (plan 1 of 4) ([#71](https://github.com/SpeedySpec/speedyspec-server/issues/71)) ([cd9b7d8](https://github.com/SpeedySpec/speedyspec-server/commit/cd9b7d83fa4b1392829c8c3ebb48a635e1cf2554))
* **theme-json:** resolver and global styles (plan 4 of 4) ([#91](https://github.com/SpeedySpec/speedyspec-server/issues/91)) ([bbd4c1b](https://github.com/SpeedySpec/speedyspec-server/commit/bbd4c1be590f7098245e0e9cf254c995c199e3aa))
* **theme-json:** security, duotone and variables (plan 3 of 4) ([#82](https://github.com/SpeedySpec/speedyspec-server/issues/82)) ([de77f9b](https://github.com/SpeedySpec/speedyspec-server/commit/de77f9b23cedc05660b91fc46d52fdf261d78f76))
* **theme-json:** stylesheet (plan 2 of 4) ([#75](https://github.com/SpeedySpec/speedyspec-server/issues/75)) ([3381213](https://github.com/SpeedySpec/speedyspec-server/commit/338121359b5e3c796879121823a00587f9996579))


### Bug Fixes

* **compat:** one release mirror that never writes through a link ([#103](https://github.com/SpeedySpec/speedyspec-server/issues/103)) ([0360bec](https://github.com/SpeedySpec/speedyspec-server/commit/0360bec85ddae1f7a8f543b1931d7a1e429e110c))
* **deps:** build on sha2 0.11, hmac 0.13 and redis 1.8 ([#130](https://github.com/SpeedySpec/speedyspec-server/issues/130)) ([defa7b2](https://github.com/SpeedySpec/speedyspec-server/commit/defa7b2e94489cc044fa8e3cf823b4b853bfcef6))
* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
</details>

<details><summary>speedyspec-wp-token-map-php: 0.8.0</summary>

## [0.8.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-token-map-php-v0.7.0...speedyspec-wp-token-map-php-v0.8.0) (2026-12-22)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* **token-map:** WP_Token_Map and the HTML5 named character references in Rust ([#51](https://github.com/SpeedySpec/speedyspec-server/issues/51)) ([672b4e8](https://github.com/SpeedySpec/speedyspec-server/commit/672b4e88e5efecbe05d5495f9dd85ad460722b5f))


### Bug Fixes

* **compat:** one release mirror that never writes through a link ([#103](https://github.com/SpeedySpec/speedyspec-server/issues/103)) ([0360bec](https://github.com/SpeedySpec/speedyspec-server/commit/0360bec85ddae1f7a8f543b1931d7a1e429e110c))
* **deps:** build on sha2 0.11, hmac 0.13 and redis 1.8 ([#130](https://github.com/SpeedySpec/speedyspec-server/issues/130)) ([defa7b2](https://github.com/SpeedySpec/speedyspec-server/commit/defa7b2e94489cc044fa8e3cf823b4b853bfcef6))
* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-wp-users-php: 0.10.0</summary>

## [0.10.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-users-php-v0.9.1...speedyspec-wp-users-php-v0.10.0) (2026-12-22)


### Features

* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* **users:** keys and nonces native (users port, phase 6) ([#217](https://github.com/SpeedySpec/speedyspec-server/issues/217)) ([745dc9c](https://github.com/SpeedySpec/speedyspec-server/commit/745dc9cef6c8e1c2cd954bf8cf9b65c749b06dfa))
* **users:** sessions and sign-in native (users port, phase 7) ([#266](https://github.com/SpeedySpec/speedyspec-server/issues/266)) ([93fbdd2](https://github.com/SpeedySpec/speedyspec-server/commit/93fbdd2334abbe4df8e7cfbd7f7c9654011d7715))
* **users:** the current user native, and the consumers' adapters (users port, phase 3) ([#190](https://github.com/SpeedySpec/speedyspec-server/issues/190)) ([5870b37](https://github.com/SpeedySpec/speedyspec-server/commit/5870b370dc75dc2ea1436fb935b7811a29dd6059))
* **users:** user writes in Rust (users phase 5) ([#197](https://github.com/SpeedySpec/speedyspec-server/issues/197)) ([e1ac330](https://github.com/SpeedySpec/speedyspec-server/commit/e1ac33087c7e23a6d6db6db9d1f77ba29da35d5c))
* **users:** WP_Roles, WP_Role and map_meta_cap native (users port, phase 1) ([#182](https://github.com/SpeedySpec/speedyspec-server/issues/182)) ([5aceed2](https://github.com/SpeedySpec/speedyspec-server/commit/5aceed2609b29d846d10b8667b0e65fb5d88f556))
* **users:** WP_User and reading users native (users port, phase 2) ([#183](https://github.com/SpeedySpec/speedyspec-server/issues/183)) ([d6199f6](https://github.com/SpeedySpec/speedyspec-server/commit/d6199f6359ffaaf22cc19511dc7afa1a35a41874))
* **users:** WP_User_Query and the user counts native (users port, phase 4) ([#194](https://github.com/SpeedySpec/speedyspec-server/issues/194)) ([66c04e9](https://github.com/SpeedySpec/speedyspec-server/commit/66c04e9dd47d7a0c72a5592d47c0db2fccfe4e57))


### Bug Fixes

* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
* **users:** Keys::available() checks the keys, and Keys refuse an empty key ([906e86a](https://github.com/SpeedySpec/speedyspec-server/commit/906e86a9e56e92ed3f9eec1ed4110a9c7a53e546))
* **users:** keys.php keeps only stop(), and engine_error is not PHP's to call ([906e86a](https://github.com/SpeedySpec/speedyspec-server/commit/906e86a9e56e92ed3f9eec1ed4110a9c7a53e546))
* **users:** log every install failure that leaves keys.php out ([906e86a](https://github.com/SpeedySpec/speedyspec-server/commit/906e86a9e56e92ed3f9eec1ed4110a9c7a53e546))


### Documentation

* **users-php:** the area's determine_current_user callbacks ([#278](https://github.com/SpeedySpec/speedyspec-server/issues/278)) ([8552804](https://github.com/SpeedySpec/speedyspec-server/commit/8552804f046e73e7d4ed688416b6d507de072b97))
* **users:** name the key lookup a Composed Method, and HMAC a Rust fast path ([906e86a](https://github.com/SpeedySpec/speedyspec-server/commit/906e86a9e56e92ed3f9eec1ed4110a9c7a53e546))
</details>

<details><summary>speedyspec-wp-users-sql: 0.8.0</summary>

## [0.8.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-users-sql-v0.7.2...speedyspec-wp-users-sql-v0.8.0) (2026-12-22)


### Features

* **users:** user writes in Rust (users phase 5) ([#197](https://github.com/SpeedySpec/speedyspec-server/issues/197)) ([e1ac330](https://github.com/SpeedySpec/speedyspec-server/commit/e1ac33087c7e23a6d6db6db9d1f77ba29da35d5c))
* **users:** WP_User and reading users native (users port, phase 2) ([#183](https://github.com/SpeedySpec/speedyspec-server/issues/183)) ([d6199f6](https://github.com/SpeedySpec/speedyspec-server/commit/d6199f6359ffaaf22cc19511dc7afa1a35a41874))
</details>

<details><summary>speedyspec-wp-users-tests: 0.1.10</summary>

### Dependencies


</details>

<details><summary>speedyspec-wp-utf8-php: 0.8.0</summary>

## [0.8.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-utf8-php-v0.7.0...speedyspec-wp-utf8-php-v0.8.0) (2026-12-22)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* **i18n:** port UTF-8 helpers and the translation core to Rust ([#40](https://github.com/SpeedySpec/speedyspec-server/issues/40)) ([a33c280](https://github.com/SpeedySpec/speedyspec-server/commit/a33c280aea95983fb42f767da042812523db7068))
* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Bug Fixes

* **compat:** one release mirror that never writes through a link ([#103](https://github.com/SpeedySpec/speedyspec-server/issues/103)) ([0360bec](https://github.com/SpeedySpec/speedyspec-server/commit/0360bec85ddae1f7a8f543b1931d7a1e429e110c))
* **deps:** build on sha2 0.11, hmac 0.13 and redis 1.8 ([#130](https://github.com/SpeedySpec/speedyspec-server/issues/130)) ([defa7b2](https://github.com/SpeedySpec/speedyspec-server/commit/defa7b2e94489cc044fa8e3cf823b4b853bfcef6))
* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-xmlrpc-php: 0.11.0</summary>

## [0.11.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-xmlrpc-php-v0.10.0...speedyspec-xmlrpc-php-v0.11.0) (2026-12-22)


### Features

* **php-runtime:** strip natively declared functions from the release as it compiles ([#284](https://github.com/SpeedySpec/speedyspec-server/issues/284)) ([1a06312](https://github.com/SpeedySpec/speedyspec-server/commit/1a063122c67b1b6f2509fcae5fd9e74ff076c7ec))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* **xmlrpc:** the XML-RPC transport, with WordPress's wp_xmlrpc_server as a shim ([#111](https://github.com/SpeedySpec/speedyspec-server/issues/111)) ([ad9f242](https://github.com/SpeedySpec/speedyspec-server/commit/ad9f2423342ee4e13cc4ba7593b4363eb59ddbc8))


### Bug Fixes

* **deps:** build on sha2 0.11, hmac 0.13 and redis 1.8 ([#130](https://github.com/SpeedySpec/speedyspec-server/issues/130)) ([defa7b2](https://github.com/SpeedySpec/speedyspec-server/commit/defa7b2e94489cc044fa8e3cf823b4b853bfcef6))
* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump base64 from 0.22.1 to 0.23.1 ([#174](https://github.com/SpeedySpec/speedyspec-server/issues/174)) ([d6b9297](https://github.com/SpeedySpec/speedyspec-server/commit/d6b9297571fcf42baed5b7a91f0b257f22bfeff8))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
</details>

---
This PR was generated with [Release Please](https://github.com/googleapis/release-please). See [documentation](https://github.com/googleapis/release-please#release-please).