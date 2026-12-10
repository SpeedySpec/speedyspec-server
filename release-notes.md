:robot: I have created a release *beep* *boop*
---


<details><summary>speedyspec-abilities-php: 0.8.0</summary>

## [0.8.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-abilities-php-v0.7.0...speedyspec-abilities-php-v0.8.0) (2026-12-10)


### Features

* **abilities:** the Abilities transport, with WP_Ability as a shim and every operation an ability ([#113](https://github.com/SpeedySpec/speedyspec-server/issues/113)) ([450dce9](https://github.com/SpeedySpec/speedyspec-server/commit/450dce9530e157fb30e6817d32335701423afb72))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Bug Fixes

* **deps:** build on sha2 0.11, hmac 0.13 and redis 1.8 ([#130](https://github.com/SpeedySpec/speedyspec-server/issues/130)) ([defa7b2](https://github.com/SpeedySpec/speedyspec-server/commit/defa7b2e94489cc044fa8e3cf823b4b853bfcef6))
* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
</details>

<details><summary>speedyspec-admin: 0.6.0</summary>

## [0.6.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-v0.5.0...speedyspec-admin-v0.6.0) (2026-12-10)


### Features

* **admin:** the admin API shell (ss-admin-api phase 2) ([#205](https://github.com/SpeedySpec/speedyspec-server/issues/205)) ([b5748d6](https://github.com/SpeedySpec/speedyspec-server/commit/b5748d630fcce9e09deb408136f618ad56584a23))
* **admin:** the People routes (users and privacy requests) ([#213](https://github.com/SpeedySpec/speedyspec-server/issues/213)) ([9b6c916](https://github.com/SpeedySpec/speedyspec-server/commit/9b6c9162309482513abee2181003fd5722a20fc7))
* **admin:** the settings screens in wp-admin/v1 ([#227](https://github.com/SpeedySpec/speedyspec-server/issues/227)) ([5031f96](https://github.com/SpeedySpec/speedyspec-server/commit/5031f96be0ab757a5b841f7b350518a8fde71675))
* the admin API foundation: ss-admin-api/v1 in the PHP runtime ([#169](https://github.com/SpeedySpec/speedyspec-server/issues/169)) ([d95d5d1](https://github.com/SpeedySpec/speedyspec-server/commit/d95d5d134781e84e6a849a69130221f107b1780d))
</details>

<details><summary>speedyspec-admin-extensions: 0.3.0</summary>

## [0.3.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-extensions-v0.2.0...speedyspec-admin-extensions-v0.3.0) (2026-12-10)


### Features

* **admin:** the extension routes (plugins, themes, directory, uploads, file editor) ([#215](https://github.com/SpeedySpec/speedyspec-server/issues/215)) ([9d15a1a](https://github.com/SpeedySpec/speedyspec-server/commit/9d15a1a0867e97972c4f612a15c1bbc82cda8b41))
</details>

<details><summary>speedyspec-admin-journal: 0.2.0</summary>

## [0.2.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-journal-v0.1.0...speedyspec-admin-journal-v0.2.0) (2026-12-10)


### Features

* **admin:** the offline journal (ss-admin-api phase 5) ([#219](https://github.com/SpeedySpec/speedyspec-server/issues/219)) ([d9e2154](https://github.com/SpeedySpec/speedyspec-server/commit/d9e21541bbe71cd34377bb5b7801ab4b41bbc802))
</details>

<details><summary>speedyspec-admin-journal-sql: 0.2.0</summary>

## [0.2.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-journal-sql-v0.1.0...speedyspec-admin-journal-sql-v0.2.0) (2026-12-10)


### Features

* **admin:** the offline journal (ss-admin-api phase 5) ([#219](https://github.com/SpeedySpec/speedyspec-server/issues/219)) ([d9e2154](https://github.com/SpeedySpec/speedyspec-server/commit/d9e21541bbe71cd34377bb5b7801ab4b41bbc802))
</details>

<details><summary>speedyspec-admin-members: 0.3.0</summary>

## [0.3.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-members-v0.2.0...speedyspec-admin-members-v0.3.0) (2026-12-10)


### Features

* **admin:** API token connections: token auth, scopes and the hub's gateway ([#258](https://github.com/SpeedySpec/speedyspec-server/issues/258)) ([39e2865](https://github.com/SpeedySpec/speedyspec-server/commit/39e2865ac5a4de813289ec9f84ae1470534f73d8))
* **admin:** connected installations at the hub: members, grants, My Sites ([#211](https://github.com/SpeedySpec/speedyspec-server/issues/211)) ([aebf12e](https://github.com/SpeedySpec/speedyspec-server/commit/aebf12ef3b2c5051adc2cf0a6dfc0b9fa9cec85d))
* **runtime:** the FastCGI front and a worker pool per connected installation ([#235](https://github.com/SpeedySpec/speedyspec-server/issues/235)) ([0ff54f7](https://github.com/SpeedySpec/speedyspec-server/commit/0ff54f73286af53d50b0b5ba43a49085618d7e7f))
* **users:** keys and nonces native (users port, phase 6) ([#217](https://github.com/SpeedySpec/speedyspec-server/issues/217)) ([745dc9c](https://github.com/SpeedySpec/speedyspec-server/commit/745dc9cef6c8e1c2cd954bf8cf9b65c749b06dfa))


### Build System

* **deps:** bump base64 from 0.22.1 to 0.23.1 ([#244](https://github.com/SpeedySpec/speedyspec-server/issues/244)) ([f208eec](https://github.com/SpeedySpec/speedyspec-server/commit/f208eec7219f0874a7f57e8f22756cf1b889875d))
* **deps:** bump getrandom from 0.3.4 to 0.4.3 ([#232](https://github.com/SpeedySpec/speedyspec-server/issues/232)) ([c1e0442](https://github.com/SpeedySpec/speedyspec-server/commit/c1e04420bebc5d5e7f83fc7df5f0e3e998a94aa2))
</details>

<details><summary>speedyspec-admin-members-http: 0.2.0</summary>

## [0.2.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-members-http-v0.1.0...speedyspec-admin-members-http-v0.2.0) (2026-12-10)


### Features

* **admin:** API token connections: token auth, scopes and the hub's gateway ([#258](https://github.com/SpeedySpec/speedyspec-server/issues/258)) ([39e2865](https://github.com/SpeedySpec/speedyspec-server/commit/39e2865ac5a4de813289ec9f84ae1470534f73d8))
</details>

<details><summary>speedyspec-admin-members-sql: 0.3.0</summary>

## [0.3.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-members-sql-v0.2.0...speedyspec-admin-members-sql-v0.3.0) (2026-12-10)


### Features

* **admin:** connected installations at the hub: members, grants, My Sites ([#211](https://github.com/SpeedySpec/speedyspec-server/issues/211)) ([aebf12e](https://github.com/SpeedySpec/speedyspec-server/commit/aebf12ef3b2c5051adc2cf0a6dfc0b9fa9cec85d))
</details>

<details><summary>speedyspec-admin-parity: 0.3.0</summary>

## [0.3.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-parity-v0.2.0...speedyspec-admin-parity-v0.3.0) (2026-12-10)


### Features

* **admin:** API token connections: token auth, scopes and the hub's gateway ([#258](https://github.com/SpeedySpec/speedyspec-server/issues/258)) ([39e2865](https://github.com/SpeedySpec/speedyspec-server/commit/39e2865ac5a4de813289ec9f84ae1470534f73d8))
* **admin:** connected installations at the hub: members, grants, My Sites ([#211](https://github.com/SpeedySpec/speedyspec-server/issues/211)) ([aebf12e](https://github.com/SpeedySpec/speedyspec-server/commit/aebf12ef3b2c5051adc2cf0a6dfc0b9fa9cec85d))
* **admin:** the admin API shell (ss-admin-api phase 2) ([#205](https://github.com/SpeedySpec/speedyspec-server/issues/205)) ([b5748d6](https://github.com/SpeedySpec/speedyspec-server/commit/b5748d630fcce9e09deb408136f618ad56584a23))
* **admin:** the extension routes (plugins, themes, directory, uploads, file editor) ([#215](https://github.com/SpeedySpec/speedyspec-server/issues/215)) ([9d15a1a](https://github.com/SpeedySpec/speedyspec-server/commit/9d15a1a0867e97972c4f612a15c1bbc82cda8b41))
* **admin:** the offline journal (ss-admin-api phase 5) ([#219](https://github.com/SpeedySpec/speedyspec-server/issues/219)) ([d9e2154](https://github.com/SpeedySpec/speedyspec-server/commit/d9e21541bbe71cd34377bb5b7801ab4b41bbc802))
* **admin:** the People routes (users and privacy requests) ([#213](https://github.com/SpeedySpec/speedyspec-server/issues/213)) ([9b6c916](https://github.com/SpeedySpec/speedyspec-server/commit/9b6c9162309482513abee2181003fd5722a20fc7))
* **admin:** the settings screens in wp-admin/v1 ([#227](https://github.com/SpeedySpec/speedyspec-server/issues/227)) ([5031f96](https://github.com/SpeedySpec/speedyspec-server/commit/5031f96be0ab757a5b841f7b350518a8fde71675))
* **runtime:** the FastCGI front and a worker pool per connected installation ([#235](https://github.com/SpeedySpec/speedyspec-server/issues/235)) ([0ff54f7](https://github.com/SpeedySpec/speedyspec-server/commit/0ff54f73286af53d50b0b5ba43a49085618d7e7f))
* the admin API foundation: ss-admin-api/v1 in the PHP runtime ([#169](https://github.com/SpeedySpec/speedyspec-server/issues/169)) ([d95d5d1](https://github.com/SpeedySpec/speedyspec-server/commit/d95d5d134781e84e6a849a69130221f107b1780d))


### Bug Fixes

* **admin-parity:** quote the parity binary in the recording scripts ([#240](https://github.com/SpeedySpec/speedyspec-server/issues/240)) ([cf2bf14](https://github.com/SpeedySpec/speedyspec-server/commit/cf2bf14d0e7f86078bd5ef0c3dc807aa05950bb5))
</details>

<details><summary>speedyspec-admin-php: 0.6.0</summary>

## [0.6.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-php-v0.5.0...speedyspec-admin-php-v0.6.0) (2026-12-10)


### Features

* **admin:** API token connections: token auth, scopes and the hub's gateway ([#258](https://github.com/SpeedySpec/speedyspec-server/issues/258)) ([39e2865](https://github.com/SpeedySpec/speedyspec-server/commit/39e2865ac5a4de813289ec9f84ae1470534f73d8))
* **admin:** connected installations at the hub: members, grants, My Sites ([#211](https://github.com/SpeedySpec/speedyspec-server/issues/211)) ([aebf12e](https://github.com/SpeedySpec/speedyspec-server/commit/aebf12ef3b2c5051adc2cf0a6dfc0b9fa9cec85d))
* **admin:** live transports for the admin API (WebSocket and WebTransport) ([#218](https://github.com/SpeedySpec/speedyspec-server/issues/218)) ([8233f01](https://github.com/SpeedySpec/speedyspec-server/commit/8233f01922eedc11faee8a251eeffe41efdfa78f))
* **admin:** the admin API shell (ss-admin-api phase 2) ([#205](https://github.com/SpeedySpec/speedyspec-server/issues/205)) ([b5748d6](https://github.com/SpeedySpec/speedyspec-server/commit/b5748d630fcce9e09deb408136f618ad56584a23))
* **admin:** the extension routes (plugins, themes, directory, uploads, file editor) ([#215](https://github.com/SpeedySpec/speedyspec-server/issues/215)) ([9d15a1a](https://github.com/SpeedySpec/speedyspec-server/commit/9d15a1a0867e97972c4f612a15c1bbc82cda8b41))
* **admin:** the offline journal (ss-admin-api phase 5) ([#219](https://github.com/SpeedySpec/speedyspec-server/issues/219)) ([d9e2154](https://github.com/SpeedySpec/speedyspec-server/commit/d9e21541bbe71cd34377bb5b7801ab4b41bbc802))
* **admin:** the People routes (users and privacy requests) ([#213](https://github.com/SpeedySpec/speedyspec-server/issues/213)) ([9b6c916](https://github.com/SpeedySpec/speedyspec-server/commit/9b6c9162309482513abee2181003fd5722a20fc7))
* **admin:** the settings screens in wp-admin/v1 ([#227](https://github.com/SpeedySpec/speedyspec-server/issues/227)) ([5031f96](https://github.com/SpeedySpec/speedyspec-server/commit/5031f96be0ab757a5b841f7b350518a8fde71675))
* **runtime:** the FastCGI front and a worker pool per connected installation ([#235](https://github.com/SpeedySpec/speedyspec-server/issues/235)) ([0ff54f7](https://github.com/SpeedySpec/speedyspec-server/commit/0ff54f73286af53d50b0b5ba43a49085618d7e7f))
* the admin API foundation: ss-admin-api/v1 in the PHP runtime ([#169](https://github.com/SpeedySpec/speedyspec-server/issues/169)) ([d95d5d1](https://github.com/SpeedySpec/speedyspec-server/commit/d95d5d134781e84e6a849a69130221f107b1780d))
* **users:** keys and nonces native (users port, phase 6) ([#217](https://github.com/SpeedySpec/speedyspec-server/issues/217)) ([745dc9c](https://github.com/SpeedySpec/speedyspec-server/commit/745dc9cef6c8e1c2cd954bf8cf9b65c749b06dfa))


### Bug Fixes

* **admin:** register the members crates for release and keep their seams ([#214](https://github.com/SpeedySpec/speedyspec-server/issues/214)) ([3c128c5](https://github.com/SpeedySpec/speedyspec-server/commit/3c128c59060cab9f4afe59307893b106545d809d))
* **deps:** build on ext-php-rs 0.17.0 with speedyspec-php 0.9.1, and fix the read_only test builds ([#251](https://github.com/SpeedySpec/speedyspec-server/issues/251)) ([4de35e5](https://github.com/SpeedySpec/speedyspec-server/commit/4de35e56a6535db5d1498c168043fe53967da3e5))


### Build System

* **deps:** bump ext-php-rs from 0.16.5 to 0.17.0 ([#233](https://github.com/SpeedySpec/speedyspec-server/issues/233)) ([3516d60](https://github.com/SpeedySpec/speedyspec-server/commit/3516d600de5d4510cde30adbce87d108addbdf96))
</details>

<details><summary>speedyspec-admin-privacy: 0.2.0</summary>

## [0.2.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-privacy-v0.1.0...speedyspec-admin-privacy-v0.2.0) (2026-12-10)


### Features

* **admin:** the People routes (users and privacy requests) ([#213](https://github.com/SpeedySpec/speedyspec-server/issues/213)) ([9b6c916](https://github.com/SpeedySpec/speedyspec-server/commit/9b6c9162309482513abee2181003fd5722a20fc7))
* **admin:** the settings screens in wp-admin/v1 ([#227](https://github.com/SpeedySpec/speedyspec-server/issues/227)) ([5031f96](https://github.com/SpeedySpec/speedyspec-server/commit/5031f96be0ab757a5b841f7b350518a8fde71675))
</details>

<details><summary>speedyspec-admin-rest: 0.6.0</summary>

## [0.6.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-rest-v0.5.0...speedyspec-admin-rest-v0.6.0) (2026-12-10)


### Features

* **admin:** API token connections: token auth, scopes and the hub's gateway ([#258](https://github.com/SpeedySpec/speedyspec-server/issues/258)) ([39e2865](https://github.com/SpeedySpec/speedyspec-server/commit/39e2865ac5a4de813289ec9f84ae1470534f73d8))
* **admin:** the admin API shell (ss-admin-api phase 2) ([#205](https://github.com/SpeedySpec/speedyspec-server/issues/205)) ([b5748d6](https://github.com/SpeedySpec/speedyspec-server/commit/b5748d630fcce9e09deb408136f618ad56584a23))
* **admin:** the offline journal (ss-admin-api phase 5) ([#219](https://github.com/SpeedySpec/speedyspec-server/issues/219)) ([d9e2154](https://github.com/SpeedySpec/speedyspec-server/commit/d9e21541bbe71cd34377bb5b7801ab4b41bbc802))
* **runtime:** the FastCGI front and a worker pool per connected installation ([#235](https://github.com/SpeedySpec/speedyspec-server/issues/235)) ([0ff54f7](https://github.com/SpeedySpec/speedyspec-server/commit/0ff54f73286af53d50b0b5ba43a49085618d7e7f))
* the admin API foundation: ss-admin-api/v1 in the PHP runtime ([#169](https://github.com/SpeedySpec/speedyspec-server/issues/169)) ([d95d5d1](https://github.com/SpeedySpec/speedyspec-server/commit/d95d5d134781e84e6a849a69130221f107b1780d))


### Bug Fixes

* **deps:** build on ext-php-rs 0.17.0 with speedyspec-php 0.9.1, and fix the read_only test builds ([#251](https://github.com/SpeedySpec/speedyspec-server/issues/251)) ([4de35e5](https://github.com/SpeedySpec/speedyspec-server/commit/4de35e56a6535db5d1498c168043fe53967da3e5))


### Code Refactoring

* **admin-rest:** take NativeRoutes, REST and the requests being dispatched from the REST contracts ([#220](https://github.com/SpeedySpec/speedyspec-server/issues/220)) ([9dc805f](https://github.com/SpeedySpec/speedyspec-server/commit/9dc805f6d983847d326d0067f6e9d7ae5dafb066))
</details>

<details><summary>speedyspec-admin-settings: 0.2.0</summary>

## [0.2.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-settings-v0.1.0...speedyspec-admin-settings-v0.2.0) (2026-12-10)


### Features

* **admin:** API token connections: token auth, scopes and the hub's gateway ([#258](https://github.com/SpeedySpec/speedyspec-server/issues/258)) ([39e2865](https://github.com/SpeedySpec/speedyspec-server/commit/39e2865ac5a4de813289ec9f84ae1470534f73d8))
* **admin:** the settings screens in wp-admin/v1 ([#227](https://github.com/SpeedySpec/speedyspec-server/issues/227)) ([5031f96](https://github.com/SpeedySpec/speedyspec-server/commit/5031f96be0ab757a5b841f7b350518a8fde71675))


### Bug Fixes

* **deps:** build on ext-php-rs 0.17.0 with speedyspec-php 0.9.1, and fix the read_only test builds ([#251](https://github.com/SpeedySpec/speedyspec-server/issues/251)) ([4de35e5](https://github.com/SpeedySpec/speedyspec-server/commit/4de35e56a6535db5d1498c168043fe53967da3e5))
</details>

<details><summary>speedyspec-admin-shell: 0.3.0</summary>

## [0.3.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-shell-v0.2.0...speedyspec-admin-shell-v0.3.0) (2026-12-10)


### Features

* **admin:** API token connections: token auth, scopes and the hub's gateway ([#258](https://github.com/SpeedySpec/speedyspec-server/issues/258)) ([39e2865](https://github.com/SpeedySpec/speedyspec-server/commit/39e2865ac5a4de813289ec9f84ae1470534f73d8))
* **admin:** connected installations at the hub: members, grants, My Sites ([#211](https://github.com/SpeedySpec/speedyspec-server/issues/211)) ([aebf12e](https://github.com/SpeedySpec/speedyspec-server/commit/aebf12ef3b2c5051adc2cf0a6dfc0b9fa9cec85d))
* **admin:** live transports for the admin API (WebSocket and WebTransport) ([#218](https://github.com/SpeedySpec/speedyspec-server/issues/218)) ([8233f01](https://github.com/SpeedySpec/speedyspec-server/commit/8233f01922eedc11faee8a251eeffe41efdfa78f))
* **admin:** the admin API shell (ss-admin-api phase 2) ([#205](https://github.com/SpeedySpec/speedyspec-server/issues/205)) ([b5748d6](https://github.com/SpeedySpec/speedyspec-server/commit/b5748d630fcce9e09deb408136f618ad56584a23))
* **admin:** the offline journal (ss-admin-api phase 5) ([#219](https://github.com/SpeedySpec/speedyspec-server/issues/219)) ([d9e2154](https://github.com/SpeedySpec/speedyspec-server/commit/d9e21541bbe71cd34377bb5b7801ab4b41bbc802))
* **admin:** the People routes (users and privacy requests) ([#213](https://github.com/SpeedySpec/speedyspec-server/issues/213)) ([9b6c916](https://github.com/SpeedySpec/speedyspec-server/commit/9b6c9162309482513abee2181003fd5722a20fc7))
* **admin:** the settings screens in wp-admin/v1 ([#227](https://github.com/SpeedySpec/speedyspec-server/issues/227)) ([5031f96](https://github.com/SpeedySpec/speedyspec-server/commit/5031f96be0ab757a5b841f7b350518a8fde71675))
* **runtime:** the FastCGI front and a worker pool per connected installation ([#235](https://github.com/SpeedySpec/speedyspec-server/issues/235)) ([0ff54f7](https://github.com/SpeedySpec/speedyspec-server/commit/0ff54f73286af53d50b0b5ba43a49085618d7e7f))


### Bug Fixes

* **admin:** live transports match the phase 4 rulings ([#228](https://github.com/SpeedySpec/speedyspec-server/issues/228)) ([4fbb97b](https://github.com/SpeedySpec/speedyspec-server/commit/4fbb97be2571de9b971d932d757d639cb07f892a))
</details>

<details><summary>speedyspec-admin-users: 0.2.0</summary>

## [0.2.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-admin-users-v0.1.0...speedyspec-admin-users-v0.2.0) (2026-12-10)


### Features

* **admin:** the People routes (users and privacy requests) ([#213](https://github.com/SpeedySpec/speedyspec-server/issues/213)) ([9b6c916](https://github.com/SpeedySpec/speedyspec-server/commit/9b6c9162309482513abee2181003fd5722a20fc7))
* **admin:** the settings screens in wp-admin/v1 ([#227](https://github.com/SpeedySpec/speedyspec-server/issues/227)) ([5031f96](https://github.com/SpeedySpec/speedyspec-server/commit/5031f96be0ab757a5b841f7b350518a8fde71675))
</details>

<details><summary>speedyspec-cache-kv: 0.6.0</summary>

## [0.6.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-cache-kv-v0.5.0...speedyspec-cache-kv-v0.6.0) (2026-12-10)


### Features

* NoSQL and direct stores, and their Caching Stores ([#18](https://github.com/SpeedySpec/speedyspec-server/issues/18)) ([8fc4983](https://github.com/SpeedySpec/speedyspec-server/commit/8fc498313cd9b6cd381fed1fc68e2e106a86b3b3))
* persistent object cache, transients, network options and settings ([#19](https://github.com/SpeedySpec/speedyspec-server/issues/19)) ([0c9aa4d](https://github.com/SpeedySpec/speedyspec-server/commit/0c9aa4d3a4caa5b02efcc29e2069cfd4762d5f25))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Bug Fixes

* the data-and-options port's priority deferred findings ([#25](https://github.com/SpeedySpec/speedyspec-server/issues/25)) ([e419caf](https://github.com/SpeedySpec/speedyspec-server/commit/e419cafab065729c1399298d6b1a8791b5ce9016))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-cache-routing: 0.10.0</summary>

## [0.10.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-cache-routing-v0.9.0...speedyspec-cache-routing-v0.10.0) (2026-12-10)


### Features

* persistent object cache, transients, network options and settings ([#19](https://github.com/SpeedySpec/speedyspec-server/issues/19)) ([0c9aa4d](https://github.com/SpeedySpec/speedyspec-server/commit/0c9aa4d3a4caa5b02efcc29e2069cfd4762d5f25))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-cache-sql: 0.7.1</summary>

## [0.7.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-cache-sql-v0.7.0...speedyspec-cache-sql-v0.7.1) (2026-12-10)
</details>

<details><summary>speedyspec-data-mysql: 0.4.0</summary>

## [0.4.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-data-mysql-v0.3.0...speedyspec-data-mysql-v0.4.0) (2026-12-10)


### Features

* **runtime:** the FastCGI front and a worker pool per connected installation ([#235](https://github.com/SpeedySpec/speedyspec-server/issues/235)) ([0ff54f7](https://github.com/SpeedySpec/speedyspec-server/commit/0ff54f73286af53d50b0b5ba43a49085618d7e7f))
</details>

<details><summary>speedyspec-data-redb: 0.6.0</summary>

## [0.6.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-data-redb-v0.5.0...speedyspec-data-redb-v0.6.0) (2026-12-10)


### Features

* NoSQL and direct stores, and their Caching Stores ([#18](https://github.com/SpeedySpec/speedyspec-server/issues/18)) ([8fc4983](https://github.com/SpeedySpec/speedyspec-server/commit/8fc498313cd9b6cd381fed1fc68e2e106a86b3b3))
* persistent object cache, transients, network options and settings ([#19](https://github.com/SpeedySpec/speedyspec-server/issues/19)) ([0c9aa4d](https://github.com/SpeedySpec/speedyspec-server/commit/0c9aa4d3a4caa5b02efcc29e2069cfd4762d5f25))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Bug Fixes

* **data-redb:** build against redb 5, whose range() takes the bounds without a key type ([#199](https://github.com/SpeedySpec/speedyspec-server/issues/199)) ([04b51e5](https://github.com/SpeedySpec/speedyspec-server/commit/04b51e587856a5059a59b63ab298cab299f49a34))
* the data-and-options port's priority deferred findings ([#25](https://github.com/SpeedySpec/speedyspec-server/issues/25)) ([e419caf](https://github.com/SpeedySpec/speedyspec-server/commit/e419cafab065729c1399298d6b1a8791b5ce9016))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump redb from 4.6.0 to 5.0.0 ([#189](https://github.com/SpeedySpec/speedyspec-server/issues/189)) ([2c76c06](https://github.com/SpeedySpec/speedyspec-server/commit/2c76c062ac1bf6c41a247359664366b308eaa951))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-firewall-infra-cache: 0.1.6</summary>

### Dependencies


</details>

<details><summary>speedyspec-firewall-presentation: 0.1.14</summary>

### Dependencies


</details>

<details><summary>speedyspec-front-wire: 0.2.0</summary>

## [0.2.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-front-wire-v0.1.0...speedyspec-front-wire-v0.2.0) (2026-12-10)


### Features

* **admin:** API token connections: token auth, scopes and the hub's gateway ([#258](https://github.com/SpeedySpec/speedyspec-server/issues/258)) ([39e2865](https://github.com/SpeedySpec/speedyspec-server/commit/39e2865ac5a4de813289ec9f84ae1470534f73d8))
* **runtime:** the FastCGI front and a worker pool per connected installation ([#235](https://github.com/SpeedySpec/speedyspec-server/issues/235)) ([0ff54f7](https://github.com/SpeedySpec/speedyspec-server/commit/0ff54f73286af53d50b0b5ba43a49085618d7e7f))
</details>

<details><summary>speedyspec-jws: 0.3.0</summary>

## [0.3.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-jws-v0.2.0...speedyspec-jws-v0.3.0) (2026-12-10)


### Features

* **admin:** connected installations at the hub: members, grants, My Sites ([#211](https://github.com/SpeedySpec/speedyspec-server/issues/211)) ([aebf12e](https://github.com/SpeedySpec/speedyspec-server/commit/aebf12ef3b2c5051adc2cf0a6dfc0b9fa9cec85d))
* **runtime:** the FastCGI front and a worker pool per connected installation ([#235](https://github.com/SpeedySpec/speedyspec-server/issues/235)) ([0ff54f7](https://github.com/SpeedySpec/speedyspec-server/commit/0ff54f73286af53d50b0b5ba43a49085618d7e7f))


### Bug Fixes

* **admin:** register the members crates for release and keep their seams ([#214](https://github.com/SpeedySpec/speedyspec-server/issues/214)) ([3c128c5](https://github.com/SpeedySpec/speedyspec-server/commit/3c128c59060cab9f4afe59307893b106545d809d))


### Build System

* **deps:** bump base64 from 0.22.1 to 0.23.1 ([#244](https://github.com/SpeedySpec/speedyspec-server/issues/244)) ([f208eec](https://github.com/SpeedySpec/speedyspec-server/commit/f208eec7219f0874a7f57e8f22756cf1b889875d))
</details>

<details><summary>speedyspec-php-front: 0.2.0</summary>

## [0.2.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-front-v0.1.0...speedyspec-php-front-v0.2.0) (2026-12-10)


### Features

* **admin:** API token connections: token auth, scopes and the hub's gateway ([#258](https://github.com/SpeedySpec/speedyspec-server/issues/258)) ([39e2865](https://github.com/SpeedySpec/speedyspec-server/commit/39e2865ac5a4de813289ec9f84ae1470534f73d8))
* **runtime:** the FastCGI front and a worker pool per connected installation ([#235](https://github.com/SpeedySpec/speedyspec-server/issues/235)) ([0ff54f7](https://github.com/SpeedySpec/speedyspec-server/commit/0ff54f73286af53d50b0b5ba43a49085618d7e7f))
</details>

<details><summary>speedyspec-php-runtime: 1.11.0</summary>

## [1.11.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.10.0...speedyspec-php-runtime-v1.11.0) (2026-12-10)


### Features

* **admin:** API token connections: token auth, scopes and the hub's gateway ([#258](https://github.com/SpeedySpec/speedyspec-server/issues/258)) ([39e2865](https://github.com/SpeedySpec/speedyspec-server/commit/39e2865ac5a4de813289ec9f84ae1470534f73d8))
* **admin:** the offline journal (ss-admin-api phase 5) ([#219](https://github.com/SpeedySpec/speedyspec-server/issues/219)) ([d9e2154](https://github.com/SpeedySpec/speedyspec-server/commit/d9e21541bbe71cd34377bb5b7801ab4b41bbc802))
* **admin:** the People routes (users and privacy requests) ([#213](https://github.com/SpeedySpec/speedyspec-server/issues/213)) ([9b6c916](https://github.com/SpeedySpec/speedyspec-server/commit/9b6c9162309482513abee2181003fd5722a20fc7))
* **admin:** the settings screens in wp-admin/v1 ([#227](https://github.com/SpeedySpec/speedyspec-server/issues/227)) ([5031f96](https://github.com/SpeedySpec/speedyspec-server/commit/5031f96be0ab757a5b841f7b350518a8fde71675))
* **runtime:** the FastCGI front and a worker pool per connected installation ([#235](https://github.com/SpeedySpec/speedyspec-server/issues/235)) ([0ff54f7](https://github.com/SpeedySpec/speedyspec-server/commit/0ff54f73286af53d50b0b5ba43a49085618d7e7f))


### Bug Fixes

* **admin:** live transports match the phase 4 rulings ([#228](https://github.com/SpeedySpec/speedyspec-server/issues/228)) ([4fbb97b](https://github.com/SpeedySpec/speedyspec-server/commit/4fbb97be2571de9b971d932d757d639cb07f892a))
* main's CI failures (certificate reload race, live e2e without PHP, stale features test) ([#238](https://github.com/SpeedySpec/speedyspec-server/issues/238)) ([87c826b](https://github.com/SpeedySpec/speedyspec-server/commit/87c826b60b23debda903576778cc424c71a353b9))
* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))


### Code Refactoring

* **admin-rest:** take NativeRoutes, REST and the requests being dispatched from the REST contracts ([#220](https://github.com/SpeedySpec/speedyspec-server/issues/220)) ([9dc805f](https://github.com/SpeedySpec/speedyspec-server/commit/9dc805f6d983847d326d0067f6e9d7ae5dafb066))
</details>

<details><summary>speedyspec-rest: 0.9.0</summary>

## [0.9.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-rest-v0.8.0...speedyspec-rest-v0.9.0) (2026-12-10)


### Features

* **admin:** live transports for the admin API (WebSocket and WebTransport) ([#218](https://github.com/SpeedySpec/speedyspec-server/issues/218)) ([8233f01](https://github.com/SpeedySpec/speedyspec-server/commit/8233f01922eedc11faee8a251eeffe41efdfa78f))
* **admin:** the offline journal (ss-admin-api phase 5) ([#219](https://github.com/SpeedySpec/speedyspec-server/issues/219)) ([d9e2154](https://github.com/SpeedySpec/speedyspec-server/commit/d9e21541bbe71cd34377bb5b7801ab4b41bbc802))
* **rest-php:** REST compatibility: the WP_REST_Server shim, legacy routes and rest_do_request ([#95](https://github.com/SpeedySpec/speedyspec-server/issues/95)) ([694b31b](https://github.com/SpeedySpec/speedyspec-server/commit/694b31b0073a0828d69b56cd0d17c286ab912f45))
* **rest:** the unified operation API's REST transport ([#81](https://github.com/SpeedySpec/speedyspec-server/issues/81)) ([a97ae6a](https://github.com/SpeedySpec/speedyspec-server/commit/a97ae6a66a07587e90ab3f1507f5207cc2197559))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* the admin API foundation: ss-admin-api/v1 in the PHP runtime ([#169](https://github.com/SpeedySpec/speedyspec-server/issues/169)) ([d95d5d1](https://github.com/SpeedySpec/speedyspec-server/commit/d95d5d134781e84e6a849a69130221f107b1780d))
* **xmlrpc:** the XML-RPC transport, with WordPress's wp_xmlrpc_server as a shim ([#111](https://github.com/SpeedySpec/speedyspec-server/issues/111)) ([ad9f242](https://github.com/SpeedySpec/speedyspec-server/commit/ad9f2423342ee4e13cc4ba7593b4363eb59ddbc8))


### Code Refactoring

* **admin-rest:** take NativeRoutes, REST and the requests being dispatched from the REST contracts ([#220](https://github.com/SpeedySpec/speedyspec-server/issues/220)) ([9dc805f](https://github.com/SpeedySpec/speedyspec-server/commit/9dc805f6d983847d326d0067f6e9d7ae5dafb066))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
</details>

<details><summary>speedyspec-rest-php: 0.10.0</summary>

## [0.10.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-rest-php-v0.9.0...speedyspec-rest-php-v0.10.0) (2026-12-10)


### Features

* **admin:** the admin API shell (ss-admin-api phase 2) ([#205](https://github.com/SpeedySpec/speedyspec-server/issues/205)) ([b5748d6](https://github.com/SpeedySpec/speedyspec-server/commit/b5748d630fcce9e09deb408136f618ad56584a23))
* **admin:** the offline journal (ss-admin-api phase 5) ([#219](https://github.com/SpeedySpec/speedyspec-server/issues/219)) ([d9e2154](https://github.com/SpeedySpec/speedyspec-server/commit/d9e21541bbe71cd34377bb5b7801ab4b41bbc802))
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

<details><summary>speedyspec-secrets: 0.4.0</summary>

## [0.4.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-secrets-v0.3.0...speedyspec-secrets-v0.4.0) (2026-12-10)


### Features

* **runtime:** the FastCGI front and a worker pool per connected installation ([#235](https://github.com/SpeedySpec/speedyspec-server/issues/235)) ([0ff54f7](https://github.com/SpeedySpec/speedyspec-server/commit/0ff54f73286af53d50b0b5ba43a49085618d7e7f))
* the Secrets API ([#178](https://github.com/SpeedySpec/speedyspec-server/issues/178)) ([29f892c](https://github.com/SpeedySpec/speedyspec-server/commit/29f892c70f305178718f69333d776c0b2de29678))
* **users:** keys and nonces native (users port, phase 6) ([#217](https://github.com/SpeedySpec/speedyspec-server/issues/217)) ([745dc9c](https://github.com/SpeedySpec/speedyspec-server/commit/745dc9cef6c8e1c2cd954bf8cf9b65c749b06dfa))
* Vault/OpenBao for the Secrets API ([#180](https://github.com/SpeedySpec/speedyspec-server/issues/180)) ([44a466a](https://github.com/SpeedySpec/speedyspec-server/commit/44a466aece4f3bc3604004a684130f54ba58764c))


### Build System

* **deps:** bump base64 from 0.22.1 to 0.23.1 ([#174](https://github.com/SpeedySpec/speedyspec-server/issues/174)) ([d6b9297](https://github.com/SpeedySpec/speedyspec-server/commit/d6b9297571fcf42baed5b7a91f0b257f22bfeff8))
</details>

<details><summary>speedyspec-secrets-options: 0.5.0</summary>

## [0.5.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-secrets-options-v0.4.0...speedyspec-secrets-options-v0.5.0) (2026-12-10)


### Features

* the Secrets API ([#178](https://github.com/SpeedySpec/speedyspec-server/issues/178)) ([29f892c](https://github.com/SpeedySpec/speedyspec-server/commit/29f892c70f305178718f69333d776c0b2de29678))
* **users:** keys and nonces native (users port, phase 6) ([#217](https://github.com/SpeedySpec/speedyspec-server/issues/217)) ([745dc9c](https://github.com/SpeedySpec/speedyspec-server/commit/745dc9cef6c8e1c2cd954bf8cf9b65c749b06dfa))


### Build System

* **deps:** bump base64 from 0.22.1 to 0.23.1 ([#174](https://github.com/SpeedySpec/speedyspec-server/issues/174)) ([d6b9297](https://github.com/SpeedySpec/speedyspec-server/commit/d6b9297571fcf42baed5b7a91f0b257f22bfeff8))
</details>

<details><summary>speedyspec-secrets-php: 0.4.0</summary>

## [0.4.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-secrets-php-v0.3.0...speedyspec-secrets-php-v0.4.0) (2026-12-10)


### Features

* the Secrets API ([#178](https://github.com/SpeedySpec/speedyspec-server/issues/178)) ([29f892c](https://github.com/SpeedySpec/speedyspec-server/commit/29f892c70f305178718f69333d776c0b2de29678))
* **users:** keys and nonces native (users port, phase 6) ([#217](https://github.com/SpeedySpec/speedyspec-server/issues/217)) ([745dc9c](https://github.com/SpeedySpec/speedyspec-server/commit/745dc9cef6c8e1c2cd954bf8cf9b65c749b06dfa))


### Build System

* **deps:** bump ext-php-rs from 0.16.5 to 0.17.0 ([#233](https://github.com/SpeedySpec/speedyspec-server/issues/233)) ([3516d60](https://github.com/SpeedySpec/speedyspec-server/commit/3516d600de5d4510cde30adbce87d108addbdf96))
</details>

<details><summary>speedyspec-secrets-sodium: 0.4.0</summary>

## [0.4.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-secrets-sodium-v0.3.0...speedyspec-secrets-sodium-v0.4.0) (2026-12-10)


### Features

* the Secrets API ([#178](https://github.com/SpeedySpec/speedyspec-server/issues/178)) ([29f892c](https://github.com/SpeedySpec/speedyspec-server/commit/29f892c70f305178718f69333d776c0b2de29678))
* **users:** keys and nonces native (users port, phase 6) ([#217](https://github.com/SpeedySpec/speedyspec-server/issues/217)) ([745dc9c](https://github.com/SpeedySpec/speedyspec-server/commit/745dc9cef6c8e1c2cd954bf8cf9b65c749b06dfa))
</details>

<details><summary>speedyspec-secrets-vault: 0.4.0</summary>

## [0.4.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-secrets-vault-v0.3.0...speedyspec-secrets-vault-v0.4.0) (2026-12-10)


### Features

* **users:** keys and nonces native (users port, phase 6) ([#217](https://github.com/SpeedySpec/speedyspec-server/issues/217)) ([745dc9c](https://github.com/SpeedySpec/speedyspec-server/commit/745dc9cef6c8e1c2cd954bf8cf9b65c749b06dfa))
* Vault/OpenBao for the Secrets API ([#180](https://github.com/SpeedySpec/speedyspec-server/issues/180)) ([44a466a](https://github.com/SpeedySpec/speedyspec-server/commit/44a466aece4f3bc3604004a684130f54ba58764c))


### Bug Fixes

* **build:** the release cycle no longer stops at speedyspec-secrets-vault ([#191](https://github.com/SpeedySpec/speedyspec-server/issues/191)) ([f02d999](https://github.com/SpeedySpec/speedyspec-server/commit/f02d999bee2199e42bec10c113bd616a3677ed61))
* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))


### Build System

* **deps:** bump base64 from 0.22.1 to 0.23.1 ([#174](https://github.com/SpeedySpec/speedyspec-server/issues/174)) ([d6b9297](https://github.com/SpeedySpec/speedyspec-server/commit/d6b9297571fcf42baed5b7a91f0b257f22bfeff8))
</details>

<details><summary>speedyspec-server: 0.5.1</summary>

## [0.5.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-v0.5.0...speedyspec-server-v0.5.1) (2026-12-10)


### Bug Fixes

* main's CI failures (certificate reload race, live e2e without PHP, stale features test) ([#238](https://github.com/SpeedySpec/speedyspec-server/issues/238)) ([87c826b](https://github.com/SpeedySpec/speedyspec-server/commit/87c826b60b23debda903576778cc424c71a353b9))


### Build System

* **deps:** bump toml from 0.9.12+spec-1.1.0 to 1.2.1+spec-1.1.0 ([#242](https://github.com/SpeedySpec/speedyspec-server/issues/242)) ([2321a46](https://github.com/SpeedySpec/speedyspec-server/commit/2321a46d86335987eb4b9e45f8d12a95c88f9dfe))
</details>

<details><summary>speedyspec-server-app: 0.5.0</summary>

## [0.5.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-app-v0.4.2...speedyspec-server-app-v0.5.0) (2026-12-10)


### Features

* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Bug Fixes

* **deps:** build on sha2 0.11, hmac 0.13 and redis 1.8 ([#130](https://github.com/SpeedySpec/speedyspec-server/issues/130)) ([defa7b2](https://github.com/SpeedySpec/speedyspec-server/commit/defa7b2e94489cc044fa8e3cf823b4b853bfcef6))


### Build System

* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-server-domain: 0.5.0</summary>

## [0.5.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-domain-v0.4.0...speedyspec-server-domain-v0.5.0) (2026-12-10)


### Features

* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* **server:** live mounts for WebSocket and WebTransport ([#212](https://github.com/SpeedySpec/speedyspec-server/issues/212)) ([e28c201](https://github.com/SpeedySpec/speedyspec-server/commit/e28c2011e13d8875ca16d94b9f1e5743496976df))
* **wp-cron:** WordPress's cron scheduling API in Rust, every write a compare-and-swap ([#86](https://github.com/SpeedySpec/speedyspec-server/issues/86)) ([97fdc98](https://github.com/SpeedySpec/speedyspec-server/commit/97fdc98fd55444b5036e23f2b4301231ac4f260c))


### Bug Fixes

* **build:** the release cycle no longer stops at speedyspec-secrets-vault ([#191](https://github.com/SpeedySpec/speedyspec-server/issues/191)) ([f02d999](https://github.com/SpeedySpec/speedyspec-server/commit/f02d999bee2199e42bec10c113bd616a3677ed61))
* **ci:** close the gaps in the platform freeze ([#121](https://github.com/SpeedySpec/speedyspec-server/issues/121)) ([73a4172](https://github.com/SpeedySpec/speedyspec-server/commit/73a41725f173ddfedc915c4708199f28396ac850))
* **release:** test only the crates a component is built from ([#24](https://github.com/SpeedySpec/speedyspec-server/issues/24)) ([c968de2](https://github.com/SpeedySpec/speedyspec-server/commit/c968de2d50ca8d11dd6b167a3b5206eb9ad89c02))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))


### Continuous Integration

* freeze the paths that move to speedyspec-platform ([#120](https://github.com/SpeedySpec/speedyspec-server/issues/120)) ([bcd2fc6](https://github.com/SpeedySpec/speedyspec-server/commit/bcd2fc6fab4fb916b48a0aceaec7febbd319aa8a))
* release the server and the PHP runtime, with indexes on Pages ([#11](https://github.com/SpeedySpec/speedyspec-server/issues/11)) ([92263dd](https://github.com/SpeedySpec/speedyspec-server/commit/92263dd52a873ec9658ada0950cd7a0b191a3443))
</details>

<details><summary>speedyspec-server-gate: 0.3.0</summary>

## [0.3.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-gate-v0.2.2...speedyspec-server-gate-v0.3.0) (2026-12-10)


### Features

* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Build System

* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-server-infra-access-dev: 0.3.0</summary>

## [0.3.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-infra-access-dev-v0.2.2...speedyspec-server-infra-access-dev-v0.3.0) (2026-12-10)


### Features

* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Build System

* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-server-infra-fs: 0.5.0</summary>

## [0.5.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-infra-fs-v0.4.2...speedyspec-server-infra-fs-v0.5.0) (2026-12-10)


### Features

* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Build System

* **deps:** bump ruzstd from 0.8.3 to 0.9.1 ([#139](https://github.com/SpeedySpec/speedyspec-server/issues/139)) ([4c23ec5](https://github.com/SpeedySpec/speedyspec-server/commit/4c23ec5492cbf9b9683a1183fb0e5236813f0214))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-server-infra-http: 0.3.0</summary>

## [0.3.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-infra-http-v0.2.2...speedyspec-server-infra-http-v0.3.0) (2026-12-10)


### Features

* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Bug Fixes

* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))


### Build System

* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-server-infra-kubernetes: 0.3.0</summary>

## [0.3.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-infra-kubernetes-v0.2.2...speedyspec-server-infra-kubernetes-v0.3.0) (2026-12-10)


### Features

* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Build System

* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-server-infra-memory: 0.5.0</summary>

## [0.5.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-infra-memory-v0.4.2...speedyspec-server-infra-memory-v0.5.0) (2026-12-10)


### Features

* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Build System

* **deps:** bump ruzstd from 0.8.3 to 0.9.1 ([#139](https://github.com/SpeedySpec/speedyspec-server/issues/139)) ([4c23ec5](https://github.com/SpeedySpec/speedyspec-server/commit/4c23ec5492cbf9b9683a1183fb0e5236813f0214))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-server-infra-minisign: 0.3.0</summary>

## [0.3.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-infra-minisign-v0.2.2...speedyspec-server-infra-minisign-v0.3.0) (2026-12-10)


### Features

* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Build System

* **deps:** bump minisign from 0.7.9 to 0.10.0 ([#127](https://github.com/SpeedySpec/speedyspec-server/issues/127)) ([e5a6fd1](https://github.com/SpeedySpec/speedyspec-server/commit/e5a6fd1d04f56ccf163ade470435f7f5c8154942))
* **deps:** bump minisign-verify from 0.2.5 to 0.3.0 ([#250](https://github.com/SpeedySpec/speedyspec-server/issues/250)) ([15298cd](https://github.com/SpeedySpec/speedyspec-server/commit/15298cdb94f137a04d39c983b729c789340c6724))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-server-presentation: 0.5.0</summary>

## [0.5.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-presentation-v0.4.0...speedyspec-server-presentation-v0.5.0) (2026-12-10)


### Features

* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* **server:** live mounts for WebSocket and WebTransport ([#212](https://github.com/SpeedySpec/speedyspec-server/issues/212)) ([e28c201](https://github.com/SpeedySpec/speedyspec-server/commit/e28c2011e13d8875ca16d94b9f1e5743496976df))


### Build System

* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-server-static: 0.5.0</summary>

## [0.5.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-server-static-v0.4.0...speedyspec-server-static-v0.5.0) (2026-12-10)


### Features

* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Build System

* **deps:** bump brotli from 8.0.4 to 9.1.3 ([#187](https://github.com/SpeedySpec/speedyspec-server/issues/187)) ([987f50b](https://github.com/SpeedySpec/speedyspec-server/commit/987f50b46a3583a89f4268a131558d919f3f50bb))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-transport: 0.10.0</summary>

## [0.10.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-transport-v0.9.0...speedyspec-transport-v0.10.0) (2026-12-10)


### Features

* **admin:** the admin API shell (ss-admin-api phase 2) ([#205](https://github.com/SpeedySpec/speedyspec-server/issues/205)) ([b5748d6](https://github.com/SpeedySpec/speedyspec-server/commit/b5748d630fcce9e09deb408136f618ad56584a23))
* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* **rest:** the unified operation API's REST transport ([#81](https://github.com/SpeedySpec/speedyspec-server/issues/81)) ([a97ae6a](https://github.com/SpeedySpec/speedyspec-server/commit/a97ae6a66a07587e90ab3f1507f5207cc2197559))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* the admin API foundation: ss-admin-api/v1 in the PHP runtime ([#169](https://github.com/SpeedySpec/speedyspec-server/issues/169)) ([d95d5d1](https://github.com/SpeedySpec/speedyspec-server/commit/d95d5d134781e84e6a849a69130221f107b1780d))
* **transport:** the unified operation API's transport contracts ([#63](https://github.com/SpeedySpec/speedyspec-server/issues/63)) ([2156a4b](https://github.com/SpeedySpec/speedyspec-server/commit/2156a4b03126cddf8bc876969448c9151801c28f))
* **xmlrpc:** the XML-RPC transport, with WordPress's wp_xmlrpc_server as a shim ([#111](https://github.com/SpeedySpec/speedyspec-server/issues/111)) ([ad9f242](https://github.com/SpeedySpec/speedyspec-server/commit/ad9f2423342ee4e13cc4ba7593b4363eb59ddbc8))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))
</details>

<details><summary>speedyspec-transport-live: 0.2.0</summary>

## [0.2.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-transport-live-v0.1.1...speedyspec-transport-live-v0.2.0) (2026-12-10)


### Features

* **admin:** live transports for the admin API (WebSocket and WebTransport) ([#218](https://github.com/SpeedySpec/speedyspec-server/issues/218)) ([8233f01](https://github.com/SpeedySpec/speedyspec-server/commit/8233f01922eedc11faee8a251eeffe41efdfa78f))


### Bug Fixes

* **admin:** live transports match the phase 4 rulings ([#228](https://github.com/SpeedySpec/speedyspec-server/issues/228)) ([4fbb97b](https://github.com/SpeedySpec/speedyspec-server/commit/4fbb97be2571de9b971d932d757d639cb07f892a))
</details>

<details><summary>speedyspec-wp-auth-jwt: 0.3.0</summary>

## [0.3.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-auth-jwt-v0.2.0...speedyspec-wp-auth-jwt-v0.3.0) (2026-12-10)


### Features

* **admin:** connected installations at the hub: members, grants, My Sites ([#211](https://github.com/SpeedySpec/speedyspec-server/issues/211)) ([aebf12e](https://github.com/SpeedySpec/speedyspec-server/commit/aebf12ef3b2c5051adc2cf0a6dfc0b9fa9cec85d))
* **admin:** the admin API shell (ss-admin-api phase 2) ([#205](https://github.com/SpeedySpec/speedyspec-server/issues/205)) ([b5748d6](https://github.com/SpeedySpec/speedyspec-server/commit/b5748d630fcce9e09deb408136f618ad56584a23))


### Build System

* **deps:** bump base64 from 0.22.1 to 0.23.1 ([#244](https://github.com/SpeedySpec/speedyspec-server/issues/244)) ([f208eec](https://github.com/SpeedySpec/speedyspec-server/commit/f208eec7219f0874a7f57e8f22756cf1b889875d))
* **deps:** bump getrandom from 0.3.4 to 0.4.3 ([#232](https://github.com/SpeedySpec/speedyspec-server/issues/232)) ([c1e0442](https://github.com/SpeedySpec/speedyspec-server/commit/c1e04420bebc5d5e7f83fc7df5f0e3e998a94aa2))
</details>

<details><summary>speedyspec-wp-cron-options: 0.11.0</summary>

## [0.11.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-cron-options-v0.10.0...speedyspec-wp-cron-options-v0.11.0) (2026-12-10)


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

<details><summary>speedyspec-wp-cron-php: 0.11.0</summary>

## [0.11.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-cron-php-v0.10.0...speedyspec-wp-cron-php-v0.11.0) (2026-12-10)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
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

<details><summary>speedyspec-wp-crypto-php: 0.7.2</summary>

## [0.7.2](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-crypto-php-v0.7.1...speedyspec-wp-crypto-php-v0.7.2) (2026-12-10)


### Bug Fixes

* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
</details>

<details><summary>speedyspec-wp-db: 0.3.2</summary>

## [0.3.2](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-db-v0.3.1...speedyspec-wp-db-v0.3.2) (2026-12-10)
</details>

<details><summary>speedyspec-wp-db-php: 0.7.1</summary>

## [0.7.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-db-php-v0.7.0...speedyspec-wp-db-php-v0.7.1) (2026-12-10)
</details>

<details><summary>speedyspec-wp-i18n-php: 0.8.0</summary>

## [0.8.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-i18n-php-v0.7.0...speedyspec-wp-i18n-php-v0.8.0) (2026-12-10)


### Features

* **admin:** the admin API shell (ss-admin-api phase 2) ([#205](https://github.com/SpeedySpec/speedyspec-server/issues/205)) ([b5748d6](https://github.com/SpeedySpec/speedyspec-server/commit/b5748d630fcce9e09deb408136f618ad56584a23))
* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* **i18n:** native Plural_Forms, PO and MO, translation file export ([#46](https://github.com/SpeedySpec/speedyspec-server/issues/46)) ([3e18c4b](https://github.com/SpeedySpec/speedyspec-server/commit/3e18c4b5b6ac99719c5ed8d994a9bb190930a033))
* **i18n:** native WP_Locale, locale switcher, script translations and schema translation ([#43](https://github.com/SpeedySpec/speedyspec-server/issues/43)) ([7645814](https://github.com/SpeedySpec/speedyspec-server/commit/76458141de66bf07bb9c40c29fb89f5ea2738e4d))
* **i18n:** port UTF-8 helpers and the translation core to Rust ([#40](https://github.com/SpeedySpec/speedyspec-server/issues/40)) ([a33c280](https://github.com/SpeedySpec/speedyspec-server/commit/a33c280aea95983fb42f767da042812523db7068))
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

<details><summary>speedyspec-wp-kses-php: 0.5.1</summary>

## [0.5.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-kses-php-v0.5.0...speedyspec-wp-kses-php-v0.5.1) (2026-12-10)


### Bug Fixes

* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
</details>

<details><summary>speedyspec-wp-media-isolate: 0.7.0</summary>

## [0.7.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-media-isolate-v0.6.0...speedyspec-wp-media-isolate-v0.7.0) (2026-12-10)


### Features

* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* **wp-media:** read media metadata in a limited child, with a shared cache (plan 2 of 5) ([#97](https://github.com/SpeedySpec/speedyspec-server/issues/97)) ([f3bb037](https://github.com/SpeedySpec/speedyspec-server/commit/f3bb037a31fdd7f9e04b3e0be96a22fb0861a8dd))
* **wp-media:** WordPress's audio and video metadata functions on FFmpeg (plan 3 of 5) ([#100](https://github.com/SpeedySpec/speedyspec-server/issues/100)) ([d310c7a](https://github.com/SpeedySpec/speedyspec-server/commit/d310c7a67914e110f38c9f5e38869a0c73b94574))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump criterion from 0.5.1 to 0.8.2 ([#125](https://github.com/SpeedySpec/speedyspec-server/issues/125)) ([19bc660](https://github.com/SpeedySpec/speedyspec-server/commit/19bc6609bb58a4179c7b77e787f11cfe6ce10da8))
* **deps:** bump lru from 0.18.5 to 0.19.2 ([#186](https://github.com/SpeedySpec/speedyspec-server/issues/186)) ([ecc8197](https://github.com/SpeedySpec/speedyspec-server/commit/ecc8197ea2b9e8d5210ec654e3b3071c9401833a))
* **deps:** bump sha2 from 0.10.9 to 0.11.1 ([#126](https://github.com/SpeedySpec/speedyspec-server/issues/126)) ([2b9ca69](https://github.com/SpeedySpec/speedyspec-server/commit/2b9ca69892050459dece20517f9b7bfdcaf42ce4))
</details>

<details><summary>speedyspec-wp-media-php: 0.5.1</summary>

## [0.5.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-media-php-v0.5.0...speedyspec-wp-media-php-v0.5.1) (2026-12-10)


### Bug Fixes

* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
</details>

<details><summary>speedyspec-wp-meta-php: 0.6.1</summary>

## [0.6.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-meta-php-v0.6.0...speedyspec-wp-meta-php-v0.6.1) (2026-12-10)


### Bug Fixes

* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
</details>

<details><summary>speedyspec-wp-meta-sql: 0.6.1</summary>

## [0.6.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-meta-sql-v0.6.0...speedyspec-wp-meta-sql-v0.6.1) (2026-12-10)
</details>

<details><summary>speedyspec-wp-object-cache-php: 0.4.1</summary>

## [0.4.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-object-cache-php-v0.4.0...speedyspec-wp-object-cache-php-v0.4.1) (2026-12-10)


### Bug Fixes

* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
</details>

<details><summary>speedyspec-wp-options-php: 0.11.0</summary>

## [0.11.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-options-php-v0.10.0...speedyspec-wp-options-php-v0.11.0) (2026-12-10)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* persistent object cache, transients, network options and settings ([#19](https://github.com/SpeedySpec/speedyspec-server/issues/19)) ([0c9aa4d](https://github.com/SpeedySpec/speedyspec-server/commit/0c9aa4d3a4caa5b02efcc29e2069cfd4762d5f25))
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

<details><summary>speedyspec-wp-options-sql: 0.11.0</summary>

## [0.11.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-options-sql-v0.10.0...speedyspec-wp-options-sql-v0.11.0) (2026-12-10)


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

<details><summary>speedyspec-wp-password-php: 0.5.2</summary>

## [0.5.2](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-password-php-v0.5.1...speedyspec-wp-password-php-v0.5.2) (2026-12-10)


### Bug Fixes

* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
</details>

<details><summary>speedyspec-wp-posts-php: 0.9.0</summary>

## [0.9.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-posts-php-v0.8.0...speedyspec-wp-posts-php-v0.9.0) (2026-12-10)


### Features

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

<details><summary>speedyspec-wp-posts-sql: 0.5.1</summary>

## [0.5.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-posts-sql-v0.5.0...speedyspec-wp-posts-sql-v0.5.1) (2026-12-10)
</details>

<details><summary>speedyspec-wp-query: 0.6.1</summary>

## [0.6.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-query-v0.6.0...speedyspec-wp-query-v0.6.1) (2026-12-10)
</details>

<details><summary>speedyspec-wp-query-php: 0.9.0</summary>

## [0.9.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-query-php-v0.8.0...speedyspec-wp-query-php-v0.9.0) (2026-12-10)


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

<details><summary>speedyspec-wp-rewrite-php: 0.4.1</summary>

## [0.4.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-rewrite-php-v0.4.0...speedyspec-wp-rewrite-php-v0.4.1) (2026-12-10)


### Bug Fixes

* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
</details>

<details><summary>speedyspec-wp-settings: 0.2.0</summary>

## [0.2.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-settings-v0.1.0...speedyspec-wp-settings-v0.2.0) (2026-12-10)


### Features

* **admin:** the settings screens in wp-admin/v1 ([#227](https://github.com/SpeedySpec/speedyspec-server/issues/227)) ([5031f96](https://github.com/SpeedySpec/speedyspec-server/commit/5031f96be0ab757a5b841f7b350518a8fde71675))
</details>

<details><summary>speedyspec-wp-settings-php: 0.2.0</summary>

## [0.2.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-settings-php-v0.1.0...speedyspec-wp-settings-php-v0.2.0) (2026-12-10)


### Features

* **admin:** the settings screens in wp-admin/v1 ([#227](https://github.com/SpeedySpec/speedyspec-server/issues/227)) ([5031f96](https://github.com/SpeedySpec/speedyspec-server/commit/5031f96be0ab757a5b841f7b350518a8fde71675))
</details>

<details><summary>speedyspec-wp-shortcode-php: 0.5.1</summary>

## [0.5.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-shortcode-php-v0.5.0...speedyspec-wp-shortcode-php-v0.5.1) (2026-12-10)


### Bug Fixes

* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
</details>

<details><summary>speedyspec-wp-taxonomy-php: 0.5.0</summary>

## [0.5.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-taxonomy-php-v0.4.0...speedyspec-wp-taxonomy-php-v0.5.0) (2026-12-10)


### Features

* **taxonomy:** WP_Taxonomy and the taxonomy registry native (taxonomy port, phase 1) ([#156](https://github.com/SpeedySpec/speedyspec-server/issues/156)) ([bd5d107](https://github.com/SpeedySpec/speedyspec-server/commit/bd5d107c0eb19ea79985663c7ff5e41d8d033bb9))


### Bug Fixes

* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
</details>

<details><summary>speedyspec-wp-text-diff-php: 0.4.2</summary>

## [0.4.2](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-text-diff-php-v0.4.1...speedyspec-wp-text-diff-php-v0.4.2) (2026-12-10)


### Bug Fixes

* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
</details>

<details><summary>speedyspec-wp-text-php: 0.4.1</summary>

## [0.4.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-text-php-v0.4.0...speedyspec-wp-text-php-v0.4.1) (2026-12-10)


### Bug Fixes

* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
</details>

<details><summary>speedyspec-wp-theme-json-php: 0.5.1</summary>

## [0.5.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-theme-json-php-v0.5.0...speedyspec-wp-theme-json-php-v0.5.1) (2026-12-10)


### Bug Fixes

* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
</details>

<details><summary>speedyspec-wp-token-map-php: 0.5.1</summary>

## [0.5.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-token-map-php-v0.5.0...speedyspec-wp-token-map-php-v0.5.1) (2026-12-10)


### Bug Fixes

* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
</details>

<details><summary>speedyspec-wp-users: 0.6.0</summary>

## [0.6.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-users-v0.5.0...speedyspec-wp-users-v0.6.0) (2026-12-10)


### Features

* **users:** keys and nonces native (users port, phase 6) ([#217](https://github.com/SpeedySpec/speedyspec-server/issues/217)) ([745dc9c](https://github.com/SpeedySpec/speedyspec-server/commit/745dc9cef6c8e1c2cd954bf8cf9b65c749b06dfa))
* **users:** the current user native, and the consumers' adapters (users port, phase 3) ([#190](https://github.com/SpeedySpec/speedyspec-server/issues/190)) ([5870b37](https://github.com/SpeedySpec/speedyspec-server/commit/5870b370dc75dc2ea1436fb935b7811a29dd6059))
* **users:** user writes in Rust (users phase 5) ([#197](https://github.com/SpeedySpec/speedyspec-server/issues/197)) ([e1ac330](https://github.com/SpeedySpec/speedyspec-server/commit/e1ac33087c7e23a6d6db6db9d1f77ba29da35d5c))
* **users:** WP_Roles, WP_Role and map_meta_cap native (users port, phase 1) ([#182](https://github.com/SpeedySpec/speedyspec-server/issues/182)) ([5aceed2](https://github.com/SpeedySpec/speedyspec-server/commit/5aceed2609b29d846d10b8667b0e65fb5d88f556))
* **users:** WP_User and reading users native (users port, phase 2) ([#183](https://github.com/SpeedySpec/speedyspec-server/issues/183)) ([d6199f6](https://github.com/SpeedySpec/speedyspec-server/commit/d6199f6359ffaaf22cc19511dc7afa1a35a41874))
* **users:** WP_User_Query and the user counts native (users port, phase 4) ([#194](https://github.com/SpeedySpec/speedyspec-server/issues/194)) ([66c04e9](https://github.com/SpeedySpec/speedyspec-server/commit/66c04e9dd47d7a0c72a5592d47c0db2fccfe4e57))


### Bug Fixes

* **users:** Keys::available() checks the keys, and Keys refuse an empty key ([906e86a](https://github.com/SpeedySpec/speedyspec-server/commit/906e86a9e56e92ed3f9eec1ed4110a9c7a53e546))
* **users:** keys.php keeps only stop(), and engine_error is not PHP's to call ([906e86a](https://github.com/SpeedySpec/speedyspec-server/commit/906e86a9e56e92ed3f9eec1ed4110a9c7a53e546))
* **users:** log every install failure that leaves keys.php out ([906e86a](https://github.com/SpeedySpec/speedyspec-server/commit/906e86a9e56e92ed3f9eec1ed4110a9c7a53e546))


### Documentation

* **users:** name the key lookup a Composed Method, and HMAC a Rust fast path ([906e86a](https://github.com/SpeedySpec/speedyspec-server/commit/906e86a9e56e92ed3f9eec1ed4110a9c7a53e546))


### Build System

* **deps:** bump base64 from 0.22.1 to 0.23.1 ([#244](https://github.com/SpeedySpec/speedyspec-server/issues/244)) ([f208eec](https://github.com/SpeedySpec/speedyspec-server/commit/f208eec7219f0874a7f57e8f22756cf1b889875d))
* **deps:** bump getrandom from 0.3.4 to 0.4.3 ([#232](https://github.com/SpeedySpec/speedyspec-server/issues/232)) ([c1e0442](https://github.com/SpeedySpec/speedyspec-server/commit/c1e04420bebc5d5e7f83fc7df5f0e3e998a94aa2))
</details>

<details><summary>speedyspec-wp-users-memory: 0.5.0</summary>

## [0.5.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-users-memory-v0.4.0...speedyspec-wp-users-memory-v0.5.0) (2026-12-10)


### Features

* **users:** user writes in Rust (users phase 5) ([#197](https://github.com/SpeedySpec/speedyspec-server/issues/197)) ([e1ac330](https://github.com/SpeedySpec/speedyspec-server/commit/e1ac33087c7e23a6d6db6db9d1f77ba29da35d5c))
* **users:** WP_User and reading users native (users port, phase 2) ([#183](https://github.com/SpeedySpec/speedyspec-server/issues/183)) ([d6199f6](https://github.com/SpeedySpec/speedyspec-server/commit/d6199f6359ffaaf22cc19511dc7afa1a35a41874))
</details>

<details><summary>speedyspec-wp-users-php: 0.6.0</summary>

## [0.6.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-users-php-v0.5.0...speedyspec-wp-users-php-v0.6.0) (2026-12-10)


### Features

* **users:** keys and nonces native (users port, phase 6) ([#217](https://github.com/SpeedySpec/speedyspec-server/issues/217)) ([745dc9c](https://github.com/SpeedySpec/speedyspec-server/commit/745dc9cef6c8e1c2cd954bf8cf9b65c749b06dfa))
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

* **users:** name the key lookup a Composed Method, and HMAC a Rust fast path ([906e86a](https://github.com/SpeedySpec/speedyspec-server/commit/906e86a9e56e92ed3f9eec1ed4110a9c7a53e546))
</details>

<details><summary>speedyspec-wp-users-sql: 0.6.0</summary>

## [0.6.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-users-sql-v0.5.0...speedyspec-wp-users-sql-v0.6.0) (2026-12-10)


### Features

* **users:** user writes in Rust (users phase 5) ([#197](https://github.com/SpeedySpec/speedyspec-server/issues/197)) ([e1ac330](https://github.com/SpeedySpec/speedyspec-server/commit/e1ac33087c7e23a6d6db6db9d1f77ba29da35d5c))
* **users:** WP_User and reading users native (users port, phase 2) ([#183](https://github.com/SpeedySpec/speedyspec-server/issues/183)) ([d6199f6](https://github.com/SpeedySpec/speedyspec-server/commit/d6199f6359ffaaf22cc19511dc7afa1a35a41874))
</details>

<details><summary>speedyspec-wp-users-tests: 0.1.5</summary>

### Dependencies


</details>

<details><summary>speedyspec-wp-utf8-php: 0.5.1</summary>

## [0.5.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-wp-utf8-php-v0.5.0...speedyspec-wp-utf8-php-v0.5.1) (2026-12-10)


### Bug Fixes

* one rustls provider (pin ureq below 3.6), and read_only_db member probes that reach the worker ([#252](https://github.com/SpeedySpec/speedyspec-server/issues/252)) ([261da04](https://github.com/SpeedySpec/speedyspec-server/commit/261da04578f95d4fc84f8b1ebadcce88b82e73d3))
</details>

<details><summary>speedyspec-xmlrpc: 0.8.0</summary>

## [0.8.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-xmlrpc-v0.7.0...speedyspec-xmlrpc-v0.8.0) (2026-12-10)


### Features

* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))
* **xmlrpc:** the XML-RPC transport, with WordPress's wp_xmlrpc_server as a shim ([#111](https://github.com/SpeedySpec/speedyspec-server/issues/111)) ([ad9f242](https://github.com/SpeedySpec/speedyspec-server/commit/ad9f2423342ee4e13cc4ba7593b4363eb59ddbc8))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))
* **deps:** bump base64 from 0.22.1 to 0.23.1 ([#174](https://github.com/SpeedySpec/speedyspec-server/issues/174)) ([d6b9297](https://github.com/SpeedySpec/speedyspec-server/commit/d6b9297571fcf42baed5b7a91f0b257f22bfeff8))
</details>

<details><summary>speedyspec-xmlrpc-php: 0.8.0</summary>

## [0.8.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-xmlrpc-php-v0.7.0...speedyspec-xmlrpc-php-v0.8.0) (2026-12-10)


### Features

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