# Changelog

## [2.2.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v2.2.0...speedyspec-php-runtime-v2.2.1) (2026-12-23)

## [2.2.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v2.1.1...speedyspec-php-runtime-v2.2.0) (2026-12-21)


### Features

* **i18n:** text domain loading and WP_Textdomain_Registry in Rust ([#293](https://github.com/SpeedySpec/speedyspec-server/issues/293)) ([8f56cc5](https://github.com/SpeedySpec/speedyspec-server/commit/8f56cc5dafc1f86be82383da6e823a14d62b711f))
* **php:** WordPress-named natives declare WordPress's parameters, so named arguments work ([#298](https://github.com/SpeedySpec/speedyspec-server/issues/298)) ([053aa12](https://github.com/SpeedySpec/speedyspec-server/commit/053aa1259b9a7d2f3cea03e42f548fd831fcb320))
* **wp-html:** WP_HTML_Decoder, WP_HTML_Doctype_Info and the HTML API's value classes native ([#294](https://github.com/SpeedySpec/speedyspec-server/issues/294)) ([74a6c0a](https://github.com/SpeedySpec/speedyspec-server/commit/74a6c0ae60c36e7f62464a06fb7e9808a9a9719b))

## [2.1.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v2.1.0...speedyspec-php-runtime-v2.1.1) (2026-12-13)

## [2.1.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v2.0.0...speedyspec-php-runtime-v2.1.0) (2026-12-13)


### Features

* **users:** sessions and sign-in native (users port, phase 7) ([#266](https://github.com/SpeedySpec/speedyspec-server/issues/266)) ([93fbdd2](https://github.com/SpeedySpec/speedyspec-server/commit/93fbdd2334abbe4df8e7cfbd7f7c9654011d7715))

## [2.0.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.11.0...speedyspec-php-runtime-v2.0.0) (2026-12-12)


### ⚠ BREAKING CHANGES

* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261))

### Features

* **admin:** content routes (posts, media, terms, comments, links, dashboard) ([#261](https://github.com/SpeedySpec/speedyspec-server/issues/261)) ([dbc837a](https://github.com/SpeedySpec/speedyspec-server/commit/dbc837a7275042e500723f75c29ee8fe9e039908))
* **admin:** speedyspec-server runs the runtime's front for admin-api apps ([#265](https://github.com/SpeedySpec/speedyspec-server/issues/265)) ([a48168e](https://github.com/SpeedySpec/speedyspec-server/commit/a48168e072d20c3c3efc523566805920a8597c69))
* **wp-plugins:** native plugin headers and paths ([#267](https://github.com/SpeedySpec/speedyspec-server/issues/267)) ([fe74786](https://github.com/SpeedySpec/speedyspec-server/commit/fe747864bfc0f8c9a0e4da47825ff620acb256fe))


### Bug Fixes

* **admin:** phase 6 final review: token scopes across members, members can't act as the server ([#271](https://github.com/SpeedySpec/speedyspec-server/issues/271)) ([01dd1b0](https://github.com/SpeedySpec/speedyspec-server/commit/01dd1b06a6075405f1252c6bdd63d3c921cde925))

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

## [1.10.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.9.1...speedyspec-php-runtime-v1.10.0) (2026-12-07)


### Features

* **admin:** connected installations at the hub: members, grants, My Sites ([#211](https://github.com/SpeedySpec/speedyspec-server/issues/211)) ([aebf12e](https://github.com/SpeedySpec/speedyspec-server/commit/aebf12ef3b2c5051adc2cf0a6dfc0b9fa9cec85d))
* **admin:** live transports for the admin API (WebSocket and WebTransport) ([#218](https://github.com/SpeedySpec/speedyspec-server/issues/218)) ([8233f01](https://github.com/SpeedySpec/speedyspec-server/commit/8233f01922eedc11faee8a251eeffe41efdfa78f))
* **admin:** the extension routes (plugins, themes, directory, uploads, file editor) ([#215](https://github.com/SpeedySpec/speedyspec-server/issues/215)) ([9d15a1a](https://github.com/SpeedySpec/speedyspec-server/commit/9d15a1a0867e97972c4f612a15c1bbc82cda8b41))
* **users:** keys and nonces native (users port, phase 6) ([#217](https://github.com/SpeedySpec/speedyspec-server/issues/217)) ([745dc9c](https://github.com/SpeedySpec/speedyspec-server/commit/745dc9cef6c8e1c2cd954bf8cf9b65c749b06dfa))


### Bug Fixes

* **admin:** register the members crates for release and keep their seams ([#214](https://github.com/SpeedySpec/speedyspec-server/issues/214)) ([3c128c5](https://github.com/SpeedySpec/speedyspec-server/commit/3c128c59060cab9f4afe59307893b106545d809d))
* **php-runtime:** restore the admin shell dependencies a stale release PR dropped ([#208](https://github.com/SpeedySpec/speedyspec-server/issues/208)) ([a463543](https://github.com/SpeedySpec/speedyspec-server/commit/a463543c5553d45437eacdcf53acb5f2d8011633))
* **php-runtime:** the admin shell's identity through IdentityProxy ([#210](https://github.com/SpeedySpec/speedyspec-server/issues/210)) ([c72e59a](https://github.com/SpeedySpec/speedyspec-server/commit/c72e59a6f50dd49193bbe3ea9089679daba739ab))

## [1.9.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.9.0...speedyspec-php-runtime-v1.9.1) (2026-12-05)

## [1.9.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.8.0...speedyspec-php-runtime-v1.9.0) (2026-12-05)


### Features

* **users:** user writes in Rust (users phase 5) ([#197](https://github.com/SpeedySpec/speedyspec-server/issues/197)) ([e1ac330](https://github.com/SpeedySpec/speedyspec-server/commit/e1ac33087c7e23a6d6db6db9d1f77ba29da35d5c))
* **users:** WP_User_Query and the user counts native (users port, phase 4) ([#194](https://github.com/SpeedySpec/speedyspec-server/issues/194)) ([66c04e9](https://github.com/SpeedySpec/speedyspec-server/commit/66c04e9dd47d7a0c72a5592d47c0db2fccfe4e57))

## [1.8.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.7.0...speedyspec-php-runtime-v1.8.0) (2026-12-03)


### Features

* **query-php:** a native PostQuery, bound where posts asks for one ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query-php:** every worker declares WP_Query and query.php ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query-php:** WP_Query's loop, conditional and query.php natives, with masked reads ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** get_posts(), get_children(), get_pages() and wp_get_recent_posts() in Rust ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** the loop, postdata and the conditionals in Rust ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** the random-content functions in Rust ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** wp_old_slug_redirect() in Rust ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **runtime:** workers bind the native PostQuery and declare WP_Query ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* the Secrets API ([#178](https://github.com/SpeedySpec/speedyspec-server/issues/178)) ([29f892c](https://github.com/SpeedySpec/speedyspec-server/commit/29f892c70f305178718f69333d776c0b2de29678))
* **users:** the current user native, and the consumers' adapters (users port, phase 3) ([#190](https://github.com/SpeedySpec/speedyspec-server/issues/190)) ([5870b37](https://github.com/SpeedySpec/speedyspec-server/commit/5870b370dc75dc2ea1436fb935b7811a29dd6059))
* **users:** WP_Roles, WP_Role and map_meta_cap native (users port, phase 1) ([#182](https://github.com/SpeedySpec/speedyspec-server/issues/182)) ([5aceed2](https://github.com/SpeedySpec/speedyspec-server/commit/5aceed2609b29d846d10b8667b0e65fb5d88f556))
* **users:** WP_User and reading users native (users port, phase 2) ([#183](https://github.com/SpeedySpec/speedyspec-server/issues/183)) ([d6199f6](https://github.com/SpeedySpec/speedyspec-server/commit/d6199f6359ffaaf22cc19511dc7afa1a35a41874))
* Vault/OpenBao for the Secrets API ([#180](https://github.com/SpeedySpec/speedyspec-server/issues/180)) ([44a466a](https://github.com/SpeedySpec/speedyspec-server/commit/44a466aece4f3bc3604004a684130f54ba58764c))


### Bug Fixes

* **query-php:** guarded QUERY_LOOP/QUERY_CONDITIONALS bindings, RC2's dispatch and TypeErrors, failed read-backs ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query-php:** serialize() of plain values as PHP holds them ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** an ArrayAccess query and posts list work as in PHP ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** dispatch the global get_queried_object_id() on $wp_query ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** get_results() of an empty request answers null, as wpdb does ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** old-slug and random-content details folded from review ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))
* **query:** the random pool's first lookup uses the request it escaped ([84aa581](https://github.com/SpeedySpec/speedyspec-server/commit/84aa58179921d99225cb5c469392eb687bf8d06b))


### Build System

* **deps:** bump base64 from 0.22.1 to 0.23.1 ([#174](https://github.com/SpeedySpec/speedyspec-server/issues/174)) ([d6b9297](https://github.com/SpeedySpec/speedyspec-server/commit/d6b9297571fcf42baed5b7a91f0b257f22bfeff8))

## [1.7.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.6.4...speedyspec-php-runtime-v1.7.0) (2026-11-30)


### Features

* the admin API foundation: ss-admin-api/v1 in the PHP runtime ([#169](https://github.com/SpeedySpec/speedyspec-server/issues/169)) ([d95d5d1](https://github.com/SpeedySpec/speedyspec-server/commit/d95d5d134781e84e6a849a69130221f107b1780d))

## [1.6.4](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.6.3...speedyspec-php-runtime-v1.6.4) (2026-11-30)


### Bug Fixes

* **build:** restore the dependencies release PR [#154](https://github.com/SpeedySpec/speedyspec-server/issues/154) reverted ([#161](https://github.com/SpeedySpec/speedyspec-server/issues/161)) ([c7b72ba](https://github.com/SpeedySpec/speedyspec-server/commit/c7b72bac0cdfa4cdfa89ef0b52d67be7334023d9))

## [1.6.3](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.6.2...speedyspec-php-runtime-v1.6.3) (2026-11-29)

## [1.6.2](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.6.1...speedyspec-php-runtime-v1.6.2) (2026-11-29)

## [1.6.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.6.0...speedyspec-php-runtime-v1.6.1) (2026-11-29)

## [1.6.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.5.0...speedyspec-php-runtime-v1.6.0) (2026-11-29)


### Features

* **posts:** reading posts wired (posts and meta, phase 4) ([#136](https://github.com/SpeedySpec/speedyspec-server/issues/136)) ([05887e8](https://github.com/SpeedySpec/speedyspec-server/commit/05887e84f175a7913f4297e998d20ec7564a2753))
* **posts:** writing posts wired (posts and meta, phase 5a) ([#144](https://github.com/SpeedySpec/speedyspec-server/issues/144)) ([3fbedbe](https://github.com/SpeedySpec/speedyspec-server/commit/3fbedbef3249505d0496aa3587525d2e4c194112))
* **query:** WP_Meta_Query, WP_Date_Query and get_meta_sql() native (WP_Query port, phase 1) ([#148](https://github.com/SpeedySpec/speedyspec-server/issues/148)) ([82f6539](https://github.com/SpeedySpec/speedyspec-server/commit/82f653953492d1986fc8ca0dcfea7bac39169fea))
* **runtime:** every worker declares the text, content and transport ports ([#146](https://github.com/SpeedySpec/speedyspec-server/issues/146)) ([5160bd6](https://github.com/SpeedySpec/speedyspec-server/commit/5160bd66884d706942ec4fdb5ef71cdd028fa03e))


### Code Refactoring

* **options:** other seams call the options contracts ([#143](https://github.com/SpeedySpec/speedyspec-server/issues/143)) ([fa4251f](https://github.com/SpeedySpec/speedyspec-server/commit/fa4251f389d53cb190409f0518b5b0114030fab1))

## [1.5.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.4.1...speedyspec-php-runtime-v1.5.0) (2026-11-27)


### Features

* hooks, object cache and database contracts ([#119](https://github.com/SpeedySpec/speedyspec-server/issues/119)) ([dd41e75](https://github.com/SpeedySpec/speedyspec-server/commit/dd41e75146cba66185260824e753277134df3155))
* **meta:** the metadata use cases, lazy loader and native meta.php (phase 3, part 2) ([#131](https://github.com/SpeedySpec/speedyspec-server/issues/131)) ([43bb14a](https://github.com/SpeedySpec/speedyspec-server/commit/43bb14a3947d91f82af14a4c10070b91bcaffaf7))
* seam metadata and the check-seams CI step (server half of feat/seam-platform) ([#122](https://github.com/SpeedySpec/speedyspec-server/issues/122)) ([5bd3deb](https://github.com/SpeedySpec/speedyspec-server/commit/5bd3deb718aea1a7a783821c692c7412d739cb97))


### Build System

* depend on speedyspec-platform from crates.io ([#123](https://github.com/SpeedySpec/speedyspec-server/issues/123)) ([b23b23e](https://github.com/SpeedySpec/speedyspec-server/commit/b23b23ea6879cb21dfc0810bad9c63b95817465b))

## [1.4.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.4.0...speedyspec-php-runtime-v1.4.1) (2026-11-24)

## [1.4.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.3.0...speedyspec-php-runtime-v1.4.0) (2026-11-23)


### Features

* **wp-media:** WordPress's MIME list widened to every format the reader reads, and content checks through it (plan 5 of 5) ([#108](https://github.com/SpeedySpec/speedyspec-server/issues/108)) ([c3dc4ae](https://github.com/SpeedySpec/speedyspec-server/commit/c3dc4ae41fa256b14bfa3ba9c2ae3dc0924d1f4e))

## [1.3.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.2.0...speedyspec-php-runtime-v1.3.0) (2026-11-22)


### Features

* wp_text_diff() as a container port PHP can rebind ([#85](https://github.com/SpeedySpec/speedyspec-server/issues/85)) ([a71720d](https://github.com/SpeedySpec/speedyspec-server/commit/a71720d0b1061e490e399602724867c70496f002))
* **wp-cron:** WordPress's cron scheduling API in Rust, every write a compare-and-swap ([#86](https://github.com/SpeedySpec/speedyspec-server/issues/86)) ([97fdc98](https://github.com/SpeedySpec/speedyspec-server/commit/97fdc98fd55444b5036e23f2b4301231ac4f260c))
* **wp-media:** WordPress's audio and video metadata functions on FFmpeg (plan 3 of 5) ([#100](https://github.com/SpeedySpec/speedyspec-server/issues/100)) ([d310c7a](https://github.com/SpeedySpec/speedyspec-server/commit/d310c7a67914e110f38c9f5e38869a0c73b94574))
* **wp-media:** WordPress's image functions, with PHP's getimagesize() as the fast path (plan 4 of 5) ([#101](https://github.com/SpeedySpec/speedyspec-server/issues/101)) ([5e3871a](https://github.com/SpeedySpec/speedyspec-server/commit/5e3871a92151d1eccc68efad0b3813ff37bb4c78))


### Build System

* a pinned, LGPL-only static FFmpeg for media metadata (plan 1 of 5) ([#92](https://github.com/SpeedySpec/speedyspec-server/issues/92)) ([52a7b7a](https://github.com/SpeedySpec/speedyspec-server/commit/52a7b7a56270ece5a13e53dff08dce324f00883b))

## [1.2.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.1.1...speedyspec-php-runtime-v1.2.0) (2026-11-22)


### Features

* **php-runtime:** options in the worker ([#78](https://github.com/SpeedySpec/speedyspec-server/issues/78)) ([5576e38](https://github.com/SpeedySpec/speedyspec-server/commit/5576e3834c208665e4b03279ef189028c6459a0b))
* WordPress's password hashing in Rust, argon2id by default, pluggables as container ports ([#77](https://github.com/SpeedySpec/speedyspec-server/issues/77)) ([19e900e](https://github.com/SpeedySpec/speedyspec-server/commit/19e900efab08ceb1d210ebb2d2d5a917d97fc3e4))


### Bug Fixes

* **php-runtime:** refuse a release's db.php drop-in when the app has no site directory ([#80](https://github.com/SpeedySpec/speedyspec-server/issues/80)) ([d5dd22d](https://github.com/SpeedySpec/speedyspec-server/commit/d5dd22d5ad107487e1908e5228adee16a839ca33))
* the sodium port's review minors ([#74](https://github.com/SpeedySpec/speedyspec-server/issues/74)) ([51cf912](https://github.com/SpeedySpec/speedyspec-server/commit/51cf912812eaabcbd95638f5e6332e6c11920d18))
* **wp-password:** the password port's deferred review minors, and per-site cost ceilings ([#83](https://github.com/SpeedySpec/speedyspec-server/issues/83)) ([93e64f5](https://github.com/SpeedySpec/speedyspec-server/commit/93e64f5fdeca54f953aeb04b39cf13cc63feb3ab))

## [1.1.1](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.1.0...speedyspec-php-runtime-v1.1.1) (2026-11-22)

## [1.1.0](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.0.4...speedyspec-php-runtime-v1.1.0) (2026-11-22)


### Features

* guarantee ext-sodium, and WordPress's sodium functions in Rust ([#61](https://github.com/SpeedySpec/speedyspec-server/issues/61)) ([5caf81f](https://github.com/SpeedySpec/speedyspec-server/commit/5caf81f97db45d4e3c5ce6180d727174f80a3563))


### Build System

* publish the PHP runtime crates to crates.io ([#64](https://github.com/SpeedySpec/speedyspec-server/issues/64)) ([e56a53c](https://github.com/SpeedySpec/speedyspec-server/commit/e56a53c857e36558b1392f13fde899bccef33d59))

## [1.0.4](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.0.3...speedyspec-php-runtime-v1.0.4) (2026-11-22)

## [1.0.3](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.0.2...speedyspec-php-runtime-v1.0.3) (2026-11-21)

## [1.0.2](https://github.com/SpeedySpec/speedyspec-server/compare/speedyspec-php-runtime-v1.0.1...speedyspec-php-runtime-v1.0.2) (2026-11-21)

## 1.0.1 (2026-11-21)
