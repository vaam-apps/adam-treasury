# Changelog

## [0.19.0](https://github.com/vaam-apps/adam-treasury/compare/v0.18.1...v0.19.0) (2026-12-26)


### Features

* budgets, one owner pays for what several members spend ([#141](https://github.com/vaam-apps/adam-treasury/issues/141)) ([7bf7409](https://github.com/vaam-apps/adam-treasury/commit/7bf74094d2226d68ac2fae94553d87fb039c9216))


### Documentation

* ADR 0020, budgets, is accepted ([#143](https://github.com/vaam-apps/adam-treasury/issues/143)) ([defc65b](https://github.com/vaam-apps/adam-treasury/commit/defc65beb513a3cfa8daedfca0ae82f058d3947c))

## [0.18.1](https://github.com/vaam-apps/adam-treasury/compare/v0.18.0...v0.18.1) (2026-12-19)


### Bug Fixes

* **bench:** pass the throwaway server's options the same way as root and as a user ([#135](https://github.com/vaam-apps/adam-treasury/issues/135)) ([ca34288](https://github.com/vaam-apps/adam-treasury/commit/ca34288e9b842223c986047f781647ea474ebae1))


### Documentation

* mark ADR 0018 accepted and say a quoted number is refused ([#124](https://github.com/vaam-apps/adam-treasury/issues/124)) ([239d8f1](https://github.com/vaam-apps/adam-treasury/commit/239d8f1fe4b10191823bdb42ed0d648a6548f130))
* refresh the roadmap against release 0.18.0 ([#126](https://github.com/vaam-apps/adam-treasury/issues/126)) ([a7a9d41](https://github.com/vaam-apps/adam-treasury/commit/a7a9d41111b7565f11d1901ed17c420b48142bae))
* **roadmap:** say listMismatchedTopUps is built ([#133](https://github.com/vaam-apps/adam-treasury/issues/133)) ([7ed13ab](https://github.com/vaam-apps/adam-treasury/commit/7ed13ab6a8662bdf6047743f05d90028cf626052))


### Tests

* **bench:** run the usage benchmark through PgBouncer in session mode ([#134](https://github.com/vaam-apps/adam-treasury/issues/134)) ([bab6ca5](https://github.com/vaam-apps/adam-treasury/commit/bab6ca597e1989180438ac9dfef4cce1d4723e0b))


### Build System

* **deps:** bump rustls to 0.23.49 and build the test client as reqwest does ([#136](https://github.com/vaam-apps/adam-treasury/issues/136)) ([6b1d4ed](https://github.com/vaam-apps/adam-treasury/commit/6b1d4edb9d10cebfa026babdeea09c4120e73904))
* **deps:** Bump serde-saphyr from 3.0.0 to 3.1.0 ([#132](https://github.com/vaam-apps/adam-treasury/issues/132)) ([2501e8f](https://github.com/vaam-apps/adam-treasury/commit/2501e8ff5ce235840896028eb692a822b76e969d))
* **deps:** Bump tokio from 1.54.1 to 1.54.2 ([#131](https://github.com/vaam-apps/adam-treasury/issues/131)) ([99b2d8e](https://github.com/vaam-apps/adam-treasury/commit/99b2d8e6e68c83eec9e1e67874785fbfeeba6fee))
* **deps:** Bump tracing from 0.1.44 to 0.1.45 ([#129](https://github.com/vaam-apps/adam-treasury/issues/129)) ([296abbc](https://github.com/vaam-apps/adam-treasury/commit/296abbcf073880777cf4558fe409d66cdcd60f14))
* **deps:** Bump tracing-subscriber from 0.3.23 to 0.3.24 ([#127](https://github.com/vaam-apps/adam-treasury/issues/127)) ([1a35a99](https://github.com/vaam-apps/adam-treasury/commit/1a35a99ad1d7585c5231a156ab764acf74686ef9))


### Continuous Integration

* **deps:** Bump googleapis/release-please-action from 5.0.0 to 5.0.3 ([#128](https://github.com/vaam-apps/adam-treasury/issues/128)) ([ddd5335](https://github.com/vaam-apps/adam-treasury/commit/ddd533582365faadb467c3521cfda1a28995be09))

## [0.18.0](https://github.com/vaam-apps/adam-treasury/compare/v0.17.0...v0.18.0) (2026-12-14)


### ⚠ BREAKING CHANGES

* adam-treasury-jwt drops the `provider` module and `SetupError::Provider`.

### Features

* TLS and JWT signatures on aws-lc-rs with hybrid X25519MLKEM768 ([#123](https://github.com/vaam-apps/adam-treasury/issues/123)) ([c81ef3f](https://github.com/vaam-apps/adam-treasury/commit/c81ef3f7e4466fc233a64a6a6af0411c15ac91b6))


### Build System

* **deps:** Bump anstream from 1.0.0 to 1.0.1 ([#114](https://github.com/vaam-apps/adam-treasury/issues/114)) ([458d6b4](https://github.com/vaam-apps/adam-treasury/commit/458d6b4a7406f4b1a06b01fd96297c745102739c))
* **deps:** Bump anstyle from 1.0.14 to 1.0.15 ([#120](https://github.com/vaam-apps/adam-treasury/issues/120)) ([6a2804e](https://github.com/vaam-apps/adam-treasury/commit/6a2804e5df0e928136e35300f95b23dee6cdf013))
* **deps:** Bump cratestack-client from 0.21.2 to 0.23.1 ([#118](https://github.com/vaam-apps/adam-treasury/issues/118)) ([42ab5ff](https://github.com/vaam-apps/adam-treasury/commit/42ab5ff37d36de78e9f451384e705570f291a782))
* **deps:** bump rustls to 0.23.48 and serde-saphyr to 3.0.0 ([#122](https://github.com/vaam-apps/adam-treasury/issues/122)) ([ca60d73](https://github.com/vaam-apps/adam-treasury/commit/ca60d738fd1797a713b4c97d6f80aa7fe45096f9))


### Continuous Integration

* **deps:** Bump dtolnay/rust-toolchain ([#115](https://github.com/vaam-apps/adam-treasury/issues/115)) ([3a4606d](https://github.com/vaam-apps/adam-treasury/commit/3a4606dbbab626cf556719d006ba73512585d865))
* **deps:** Bump EmbarkStudios/cargo-deny-action from 2.1.4 to 2.1.5 ([#117](https://github.com/vaam-apps/adam-treasury/issues/117)) ([d7c161d](https://github.com/vaam-apps/adam-treasury/commit/d7c161d46e8905a605d2e8885879370e31ba0f38))

## [0.17.0](https://github.com/vaam-apps/adam-treasury/compare/v0.16.0...v0.17.0) (2026-12-10)


### Features

* **chart:** render the alert routing as an AlertmanagerConfig (TRE-16) ([#113](https://github.com/vaam-apps/adam-treasury/issues/113)) ([9920fc4](https://github.com/vaam-apps/adam-treasury/commit/9920fc48e485c66fe737ca30116cfe9e59cf7146))


### Performance

* **pg:** let a draw update its lot in the heap only (TRE-15) ([#111](https://github.com/vaam-apps/adam-treasury/issues/111)) ([74c4161](https://github.com/vaam-apps/adam-treasury/commit/74c41617111e8bb8580684061e2fc4cd5e0b77c9))

## [0.16.0](https://github.com/vaam-apps/adam-treasury/compare/v0.15.0...v0.16.0) (2026-12-10)


### ⚠ BREAKING CHANGES

* **http:** a headers-mode deployment that relied on the implicit operator role gets 403 on every operator procedure until it lists its operator subjects and its edge sends them in the subject header. router_trusting_headers takes the operators as a fourth argument and TRUSTED_ROLES is removed.

### Features

* **http:** grant the operator role in the headers mode only to listed subjects ([#108](https://github.com/vaam-apps/adam-treasury/issues/108)) ([59a3e83](https://github.com/vaam-apps/adam-treasury/commit/59a3e83e1ab2535fb7d43b443e094694506a122e))
* **http:** list the open payment mismatches for an operator ([#109](https://github.com/vaam-apps/adam-treasury/issues/109)) ([c15d537](https://github.com/vaam-apps/adam-treasury/commit/c15d537126a17ff88c41112dd60b5555deda97e0))
* **ops:** ship an Alertmanager routing example and make the vpay sandbox run fail closed ([#110](https://github.com/vaam-apps/adam-treasury/issues/110)) ([5d0cd17](https://github.com/vaam-apps/adam-treasury/commit/5d0cd17f0ad2a3354e6771c3234608be18291c25))


### Bug Fixes

* **pg:** run the single-sum ob_allowed and keep every comparison checked ([#107](https://github.com/vaam-apps/adam-treasury/issues/107)) ([fd6d984](https://github.com/vaam-apps/adam-treasury/commit/fd6d984160afa53c46d3bd113d6407b9b22cb16d))


### Performance

* **pg:** compute the month's sum in ob_allowed once ([#103](https://github.com/vaam-apps/adam-treasury/issues/103)) ([8c51199](https://github.com/vaam-apps/adam-treasury/commit/8c51199790669b0ee3872e4620e18956a1e0a623))


### Documentation

* **bench:** measure several services on one owner and getAllowed under the drain ([#106](https://github.com/vaam-apps/adam-treasury/issues/106)) ([bc676f0](https://github.com/vaam-apps/adam-treasury/commit/bc676f06fdd558099d3ca9e25907622af2dfe5be))
* document the drain batch and size the guide for 100 000 events a day ([#105](https://github.com/vaam-apps/adam-treasury/issues/105)) ([42cdbe3](https://github.com/vaam-apps/adam-treasury/commit/42cdbe3f22ce98ca1cbf6280fdbdbf912e5909b6))

## [0.15.0](https://github.com/vaam-apps/adam-treasury/compare/v0.14.0...v0.15.0) (2026-12-09)


### Features

* **bench:** add a usage benchmark and a sizing guide ([#97](https://github.com/vaam-apps/adam-treasury/issues/97)) ([5044cba](https://github.com/vaam-apps/adam-treasury/commit/5044cba201238a0bab4a69afe95d5753d6bc7e51))
* **dashboards:** show resolved top-ups next to the mismatches ([#102](https://github.com/vaam-apps/adam-treasury/issues/102)) ([fee7bf5](https://github.com/vaam-apps/adam-treasury/commit/fee7bf5dd448452ee34c9e676ab4b88d592dcb6e))
* **ops:** document and test backup and restore of the database ([#96](https://github.com/vaam-apps/adam-treasury/issues/96)) ([0821612](https://github.com/vaam-apps/adam-treasury/commit/08216127caea6c999e9884ccf0c04cc71131df9b))


### Bug Fixes

* **deps:** serde_json 1.0.157 for RUSTSEC-2026-0649 and RUSTSEC-2026-0650 ([#92](https://github.com/vaam-apps/adam-treasury/issues/92)) ([41dfd1b](https://github.com/vaam-apps/adam-treasury/commit/41dfd1b314b0328aa4714edefa6f019311861de3))


### Documentation

* add the payment mismatch runbook ([#94](https://github.com/vaam-apps/adam-treasury/issues/94)) ([5a9d3a6](https://github.com/vaam-apps/adam-treasury/commit/5a9d3a6ee5d0bf56c37ae097a3cac7701647f821))
* **alerts:** point the mismatch alert at resolveTopUp and its runbook ([#95](https://github.com/vaam-apps/adam-treasury/issues/95)) ([d537abc](https://github.com/vaam-apps/adam-treasury/commit/d537abca606dd267f01e9affbdcf627d36ba0c53))


### Tests

* **backup:** seed a top-up and a refund before the dump ([#101](https://github.com/vaam-apps/adam-treasury/issues/101)) ([c44448d](https://github.com/vaam-apps/adam-treasury/commit/c44448da27d7e9065acb2830dc212eb831714b51))


### Build System

* **deps:** bump base64 to 0.23 ([#100](https://github.com/vaam-apps/adam-treasury/issues/100)) ([a2cb30c](https://github.com/vaam-apps/adam-treasury/commit/a2cb30c6a3b5c8da44aa83bf442b397662b4afe9))
* **deps:** bump jsonwebtoken to 12 and adapt the token checks ([#99](https://github.com/vaam-apps/adam-treasury/issues/99)) ([700fd44](https://github.com/vaam-apps/adam-treasury/commit/700fd44e6e8ba772603332019b24729b4337e144))


### Continuous Integration

* **deps:** Bump actions/cache from 4.3.0 to 6.1.0 ([#73](https://github.com/vaam-apps/adam-treasury/issues/73)) ([38062a1](https://github.com/vaam-apps/adam-treasury/commit/38062a11971e8805850c8872a77306b90e623e68))
* **deps:** Bump actions/download-artifact from 4.3.0 to 8.0.2 ([#76](https://github.com/vaam-apps/adam-treasury/issues/76)) ([ab13e70](https://github.com/vaam-apps/adam-treasury/commit/ab13e70fada105f0b8e2a263ab66a655e687b0b8))
* **deps:** Bump docker/metadata-action from 5.10.0 to 6.2.0 ([#71](https://github.com/vaam-apps/adam-treasury/issues/71)) ([cd9a11b](https://github.com/vaam-apps/adam-treasury/commit/cd9a11b7338524de7947ffe33f8539217ee8deaf))
* **deps:** Bump docker/setup-buildx-action from 3.12.0 to 4.4.1 ([#74](https://github.com/vaam-apps/adam-treasury/issues/74)) ([a93f20c](https://github.com/vaam-apps/adam-treasury/commit/a93f20ce6b34db5a4d2b8a28946282008f066fbe))
* **image:** scan the image with Trivy before it is pushed ([#91](https://github.com/vaam-apps/adam-treasury/issues/91)) ([da52904](https://github.com/vaam-apps/adam-treasury/commit/da52904d7f5170cdc3d6cd53b8a14273d18114b7))
* **release:** bump cosign-installer to v4.1.4, keep cosign v2.6.1 ([#98](https://github.com/vaam-apps/adam-treasury/issues/98)) ([664bdda](https://github.com/vaam-apps/adam-treasury/commit/664bddae746aa74e1187bb923a7dcc0a72781def))

## [0.14.0](https://github.com/vaam-apps/adam-treasury/compare/v0.13.1...v0.14.0) (2026-12-04)


### Features

* **serve:** load the price book from a mounted file ([#89](https://github.com/vaam-apps/adam-treasury/issues/89)) ([126d2f3](https://github.com/vaam-apps/adam-treasury/commit/126d2f309705f6f89abcb001f1d5917e95064b6d))

## [0.13.1](https://github.com/vaam-apps/adam-treasury/compare/v0.13.0...v0.13.1) (2026-12-04)


### Bug Fixes

* **build:** sync Cargo.lock with 0.13.0 and smoke-test the built image ([#87](https://github.com/vaam-apps/adam-treasury/issues/87)) ([c00b328](https://github.com/vaam-apps/adam-treasury/commit/c00b3289d7755e1cdee8fde2675da3b4b795cea7))

## [0.13.0](https://github.com/vaam-apps/adam-treasury/compare/v0.12.1...v0.13.0) (2026-12-04)


### ⚠ BREAKING CHANGES

* the image is ghcr.io/vaam-apps/adam-treasury and the chart oci://ghcr.io/vaam-apps/charts/adam-treasury. The chart's values root is `treasury:` (was `openbilling:`), the files are under /etc/adam-treasury/, the metrics are `treasury_*` and the OTel names `treasury.*`.

### Bug Fixes

* the rename's follow-ups (ops.json schema, Grafana provisioning file, docs prose) ([#86](https://github.com/vaam-apps/adam-treasury/issues/86)) ([564dffe](https://github.com/vaam-apps/adam-treasury/commit/564dffe722cc3c4c82a419da19d7e0baf60c87e8))


### Refactoring

* rename openbilling to adam-treasury ([#84](https://github.com/vaam-apps/adam-treasury/issues/84)) ([7426091](https://github.com/vaam-apps/adam-treasury/commit/74260914f98539c73101e816589dc7e92dd52b73))

## [0.12.1](https://github.com/vaam-apps/openbilling-rs/compare/v0.12.0...v0.12.1) (2026-12-04)


### Bug Fixes

* **deps:** move to CrateStack 0.21.2 ([#83](https://github.com/vaam-apps/openbilling-rs/issues/83)) ([8bdd7c1](https://github.com/vaam-apps/openbilling-rs/commit/8bdd7c111dfb2ac73f9458b61ea8cae0bbf5856d))


### Documentation

* add a public roadmap of what is not proven yet ([#82](https://github.com/vaam-apps/openbilling-rs/issues/82)) ([230000e](https://github.com/vaam-apps/openbilling-rs/commit/230000eb3b9423d9ac6a5e3fcce1f577c3f1cc5a))
* revamp the docs to a public minimum with a small arc42 ([#80](https://github.com/vaam-apps/openbilling-rs/issues/80)) ([6c5064f](https://github.com/vaam-apps/openbilling-rs/commit/6c5064fdfe12eb2346222341dc14aac9032aa09b))

## [0.12.0](https://github.com/vaam-apps/openbilling-rs/compare/v0.11.0...v0.12.0) (2026-12-02)


### ⚠ BREAKING CHANGES

* **api:** in openbilling-sdk, AllowedInput.currency and RawUsageEventInput.currency are Option<String>; AllowedRow has two new fields, currency and accountId. The wire format only gains optional fields.

### Features

* **api:** an auth mode that trusts headers, and the ledger chooses a currency a caller leaves out ([#78](https://github.com/vaam-apps/openbilling-rs/issues/78)) ([3b1204b](https://github.com/vaam-apps/openbilling-rs/commit/3b1204b01ed3c0bb46c79efd7a50afa19078de3c))

## [0.11.0](https://github.com/vaam-apps/openbilling-rs/compare/v0.10.0...v0.11.0) (2026-12-02)


### Features

* **http:** serve the API catalogue with cratestack-catalog on CrateStack 0.21.1 ([#69](https://github.com/vaam-apps/openbilling-rs/issues/69)) ([4733972](https://github.com/vaam-apps/openbilling-rs/commit/4733972adb78da5fb9f166f386640ac00fff5a74))

## [0.10.0](https://github.com/vaam-apps/openbilling-rs/compare/v0.9.1...v0.10.0) (2026-12-01)


### Features

* **http:** serve a public API catalogue at /.well-known/api-catalog ([#66](https://github.com/vaam-apps/openbilling-rs/issues/66)) ([839934f](https://github.com/vaam-apps/openbilling-rs/commit/839934fe64b6a684a6f0902ea23febdce77d0d99))

## [0.9.1](https://github.com/vaam-apps/openbilling-rs/compare/v0.9.0...v0.9.1) (2026-11-30)


### Documentation

* **examples:** an end-to-end top-up, usage and refund you can run ([#64](https://github.com/vaam-apps/openbilling-rs/issues/64)) ([09ef535](https://github.com/vaam-apps/openbilling-rs/commit/09ef535740d1a22c8971b780064b7ac8b56c936c))

## [0.9.0](https://github.com/vaam-apps/openbilling-rs/compare/v0.8.2...v0.9.0) (2026-11-30)


### ⚠ BREAKING CHANGES

* the procedure `configure`, `Client::configure`, and the rules `incomplete_config` and `invalid_config` are removed. The service reads no environment variable but the path of its configuration file; a deployment must move its settings into the file and list its currencies and labels in it.

### Features

* currencies and labels are numbers the deployer's file names; every setting in one YAML file ([#63](https://github.com/vaam-apps/openbilling-rs/issues/63)) ([c9a5ef2](https://github.com/vaam-apps/openbilling-rs/commit/c9a5ef20b974a26dcab7cbce24c4506af4ba4c23))


### Continuous Integration

* a changes gate decides which of the eleven jobs run (ANR-1689) ([#61](https://github.com/vaam-apps/openbilling-rs/issues/61)) ([0f7c6f0](https://github.com/vaam-apps/openbilling-rs/commit/0f7c6f0feffa3dbad7ecb554f334f3b0b79d610b))

## [0.8.2](https://github.com/vaam-apps/openbilling-rs/compare/v0.8.1...v0.8.2) (2026-11-29)


### Bug Fixes

* **cell:** get_or_init runs its closure once ([#60](https://github.com/vaam-apps/openbilling-rs/issues/60)) ([658f947](https://github.com/vaam-apps/openbilling-rs/commit/658f9470e10c9d22f482883a151013bf2461866f))


### Performance

* cheap wins from the performance review (autovacuum, capped queue count, idempotency clean-up, release profile) ([#54](https://github.com/vaam-apps/openbilling-rs/issues/54)) ([646ea1d](https://github.com/vaam-apps/openbilling-rs/commit/646ea1d025ce185dc8d66dd059b2367d1b62e409))


### Refactoring

* only tokio::sync, no std lock, once-cell or channel anywhere ([#59](https://github.com/vaam-apps/openbilling-rs/issues/59)) ([ec0d0e8](https://github.com/vaam-apps/openbilling-rs/commit/ec0d0e8c5b6820fd83562505514c950dd57eecb7))


### Documentation

* adopt the AA-SSDLC skills ([#56](https://github.com/vaam-apps/openbilling-rs/issues/56)) ([79372a7](https://github.com/vaam-apps/openbilling-rs/commit/79372a72d7ab198ef12436474db3bb33629997c3))
* **adr:** accept 0011 ([#58](https://github.com/vaam-apps/openbilling-rs/issues/58)) ([e951ac9](https://github.com/vaam-apps/openbilling-rs/commit/e951ac95d067b63d50c7bdd05d94dc8c510974cb))
* restructure the docs by AA-SSDLC ([#57](https://github.com/vaam-apps/openbilling-rs/issues/57)) ([6e48692](https://github.com/vaam-apps/openbilling-rs/commit/6e48692ca108e8e290545c11f387badb6e87bac8))

## [0.8.1](https://github.com/vaam-apps/openbilling-rs/compare/v0.8.0...v0.8.1) (2026-11-29)


### Build System

* internal crates come from the root workspace ([#53](https://github.com/vaam-apps/openbilling-rs/issues/53)) ([51d40ee](https://github.com/vaam-apps/openbilling-rs/commit/51d40eef78ff6e842a3d1d89c9ac7fae23218a05))


### Continuous Integration

* cancel only a closed pull request's own pull_request and push runs ([#52](https://github.com/vaam-apps/openbilling-rs/issues/52)) ([3a54dbc](https://github.com/vaam-apps/openbilling-rs/commit/3a54dbca45fa09d6b4b2bec1ed3959660b024303))


### Chores

* **skills:** add docker-sandboxes-env ([#50](https://github.com/vaam-apps/openbilling-rs/issues/50)) ([aeeab04](https://github.com/vaam-apps/openbilling-rs/commit/aeeab04be2fb111b37b7995b266a1ae49f435746))

## [0.8.0](https://github.com/vaam-apps/openbilling-rs/compare/v0.7.1...v0.8.0) (2026-11-28)


### Features

* **pg:** configure the database pool and run behind a transaction-mode pooler ([#49](https://github.com/vaam-apps/openbilling-rs/issues/49)) ([d886aa7](https://github.com/vaam-apps/openbilling-rs/commit/d886aa7f1569846628754e89fa6e5eefefa25ad0))


### Performance

* hold every API route to a p99 under one second ([#47](https://github.com/vaam-apps/openbilling-rs/issues/47)) ([a3e1e3e](https://github.com/vaam-apps/openbilling-rs/commit/a3e1e3ea1870dca6b6d4b44bb36f092591b6072e))

## [0.7.1](https://github.com/vaam-apps/openbilling-rs/compare/v0.7.0...v0.7.1) (2026-11-28)


### Documentation

* openbilling-sdk is on crates.io, and trusted publishing is configured ([#45](https://github.com/vaam-apps/openbilling-rs/issues/45)) ([7e288b5](https://github.com/vaam-apps/openbilling-rs/commit/7e288b542b642f97b3f632eaa129cee9ffe320f8))

## [0.7.0](https://github.com/vaam-apps/openbilling-rs/compare/v0.6.0...v0.7.0) (2026-11-28)


### Features

* **auth:** read the identity provider's keys from an internal address ([#44](https://github.com/vaam-apps/openbilling-rs/issues/44)) ([057b471](https://github.com/vaam-apps/openbilling-rs/commit/057b47124ef093f038b4e105bbdec4cb64deedd4))
* **sdk:** add openbilling-sdk, a Rust client generated from the API schema, published to crates.io on a release ([#42](https://github.com/vaam-apps/openbilling-rs/issues/42)) ([0f975fa](https://github.com/vaam-apps/openbilling-rs/commit/0f975fa7e298541ee17c72c4cc72313497138493))


### Bug Fixes

* **sdk:** inherit dependencies, package the licence, bound error text, split the publish job ([#43](https://github.com/vaam-apps/openbilling-rs/issues/43)) ([61843a6](https://github.com/vaam-apps/openbilling-rs/commit/61843a6d711048a519a29d3bde1cb1022d9ce090))


### Documentation

* a two-column status table in the README, the full table in docs/features.md ([#39](https://github.com/vaam-apps/openbilling-rs/issues/39)) ([07295c7](https://github.com/vaam-apps/openbilling-rs/commit/07295c739f6b6401d6aa9f134f1ce15741f11aa6))


### Tests

* a script to try a published release in k3d ([#41](https://github.com/vaam-apps/openbilling-rs/issues/41)) ([3bb93b5](https://github.com/vaam-apps/openbilling-rs/commit/3bb93b50cd99e8f56fed0ef2f1512d29a63277c9))

## [0.6.0](https://github.com/vaam-apps/openbilling-rs/compare/v0.5.0...v0.6.0) (2026-11-28)


### Features

* an operator resolves a mismatched top-up once, by crediting its recorded terms or dismissing it ([#38](https://github.com/vaam-apps/openbilling-rs/issues/38)) ([1d5f6e8](https://github.com/vaam-apps/openbilling-rs/commit/1d5f6e8921084e0a63d45f51c73712e607839389))
* **observability:** run Alertmanager and prove an alert fires and resolves ([#37](https://github.com/vaam-apps/openbilling-rs/issues/37)) ([a98ded9](https://github.com/vaam-apps/openbilling-rs/commit/a98ded9bd27fba76fd7eaaa2c0aa333a64d77bed))
* **observability:** run the stack through Prometheus's native OTLP receiver ([#36](https://github.com/vaam-apps/openbilling-rs/issues/36)) ([deb715b](https://github.com/vaam-apps/openbilling-rs/commit/deb715b1c8d3ca339232b5f089e10c75a74199bb))
* payment and top-up panels and alerts ([#34](https://github.com/vaam-apps/openbilling-rs/issues/34)) ([58d650e](https://github.com/vaam-apps/openbilling-rs/commit/58d650edd25efb1aa8f0d5c307a3051a3bae46cb))
* read a top-up back one last time before it expires ([#35](https://github.com/vaam-apps/openbilling-rs/issues/35)) ([3eb2cee](https://github.com/vaam-apps/openbilling-rs/commit/3eb2ceed3cd64d85080777d129a463e8165dde1c))
* refuse a payment read back with changed details, and reconcile pending top-ups ([#32](https://github.com/vaam-apps/openbilling-rs/issues/32)) ([ab41e2d](https://github.com/vaam-apps/openbilling-rs/commit/ab41e2d930c651239296c0ae4fb231e80184194c))
* verify telemetry against a real Collector, Prometheus and Grafana, and ship generated alert rules ([#31](https://github.com/vaam-apps/openbilling-rs/issues/31)) ([3b7c97e](https://github.com/vaam-apps/openbilling-rs/commit/3b7c97ec1a53f411e410f470504472d786723f5c))

## [0.5.0](https://github.com/vaam-apps/openbilling-rs/compare/v0.4.0...v0.5.0) (2026-11-28)


### Features

* **pg:** detach and drop usage partitions after the window plus a margin ([#30](https://github.com/vaam-apps/openbilling-rs/issues/30)) ([eb8e8c9](https://github.com/vaam-apps/openbilling-rs/commit/eb8e8c9946866e7849be0442ce0e0cb8af08a896))
* **vpay:** mint the vpay:v1 token in the adapter ([#29](https://github.com/vaam-apps/openbilling-rs/issues/29)) ([899658d](https://github.com/vaam-apps/openbilling-rs/commit/899658dc0190d93ab06b5be38021608396f270be))


### Documentation

* **adr:** accept 0003, 0005 and 0006 (the owner's decision of 2026-11-28) ([#28](https://github.com/vaam-apps/openbilling-rs/issues/28)) ([2461e82](https://github.com/vaam-apps/openbilling-rs/commit/2461e82e45c161e3aaddf9dbbd5af2005333408c))
* say the release pipeline has run, and bring the agent guide and ADR status lines up to date ([#24](https://github.com/vaam-apps/openbilling-rs/issues/24)) ([929981a](https://github.com/vaam-apps/openbilling-rs/commit/929981a42672ea810b0c57fe562de54f5ac06ed6))


### Continuous Integration

* cancel stale runs on a newer push, a merge or a deleted branch ([#27](https://github.com/vaam-apps/openbilling-rs/issues/27)) ([eda6afe](https://github.com/vaam-apps/openbilling-rs/commit/eda6afe7b14190b35399fb7900b80432b3523dce))
* install the published chart in kind and verify the image and chart signatures ([#26](https://github.com/vaam-apps/openbilling-rs/issues/26)) ([4d4cbed](https://github.com/vaam-apps/openbilling-rs/commit/4d4cbed7c33e084238373ef7c8b6221600e3f8e1))

## [0.4.0](https://github.com/vaam-apps/openbilling-rs/compare/v0.3.0...v0.4.0) (2026-11-27)


### Features

* **telemetry:** export OTel through a layer over CrateStack's spans, and ship dashboards ([#22](https://github.com/vaam-apps/openbilling-rs/issues/22)) ([8bdaf52](https://github.com/vaam-apps/openbilling-rs/commit/8bdaf5229178c90372a0a0d9a22f8f553401efc3))
* **telemetry:** export through the OpenTelemetry SDK, and generate the dashboards with Python ([#23](https://github.com/vaam-apps/openbilling-rs/issues/23)) ([9499c5c](https://github.com/vaam-apps/openbilling-rs/commit/9499c5c8a5482718e98a1baa282f4a6d6956f054))


### Build System

* **image:** a static musl binary on distroless/static ([#20](https://github.com/vaam-apps/openbilling-rs/issues/20)) ([04667c8](https://github.com/vaam-apps/openbilling-rs/commit/04667c8b24edfec10d88a109c533bbf35aaaa6bb))

## [0.3.0](https://github.com/vaam-apps/openbilling-rs/compare/v0.2.0...v0.3.0) (2026-11-27)


### ⚠ BREAKING CHANGES

* **ledger:** LedgerStore::allowed takes an AllowedPolicy and Allowed has new fields. Under the default policy, a debt limit of 0 now refuses getAllowed with debt_limit for an owner who owes nothing (it answered balance or allowed before). getAllowed's answer gains eight fields.

### Features

* **ledger:** the allowed check compares as the deployer's YAML configuration says ([#19](https://github.com/vaam-apps/openbilling-rs/issues/19)) ([be9f04b](https://github.com/vaam-apps/openbilling-rs/commit/be9f04bb2c291faaf436fe440982dc519e1a35cc))


### Continuous Integration

* **deps:** Bump actions/create-github-app-token from 3.2.0 to 3.4.0 ([#14](https://github.com/vaam-apps/openbilling-rs/issues/14)) ([f887c24](https://github.com/vaam-apps/openbilling-rs/commit/f887c244d87cca1d6bb372e5ece18ee5161a6fd8))
* **deps:** Bump actions/upload-artifact from 4.6.2 to 7.0.2 ([#12](https://github.com/vaam-apps/openbilling-rs/issues/12)) ([05d38dc](https://github.com/vaam-apps/openbilling-rs/commit/05d38dc6b729f479480617ad0066202ae9a2fa1f))
* **deps:** Bump azure/setup-helm from 4.3.1 to 5.1.0 ([#13](https://github.com/vaam-apps/openbilling-rs/issues/13)) ([1d39b79](https://github.com/vaam-apps/openbilling-rs/commit/1d39b79c254c24b76274555c89f1066818ae6c8f))
* **deps:** Bump docker/build-push-action from 6.19.2 to 7.4.0 ([#16](https://github.com/vaam-apps/openbilling-rs/issues/16)) ([7643579](https://github.com/vaam-apps/openbilling-rs/commit/764357969a4f4ab8f5a48807abb39c4839e80426))
* **deps:** Bump docker/login-action from 3.7.0 to 4.8.0 ([#15](https://github.com/vaam-apps/openbilling-rs/issues/15)) ([0e863c2](https://github.com/vaam-apps/openbilling-rs/commit/0e863c23be9ab0dac706922def5a160f253c7bf9))

## [0.2.0](https://github.com/vaam-apps/openbilling-rs/compare/v0.1.1...v0.2.0) (2026-11-27)


### ⚠ BREAKING CHANGES

* an end-to-end suite on PostgreSQL 19, a JWT verifier, usage always booked as debt, and the API to drive them ([#17](https://github.com/vaam-apps/openbilling-rs/issues/17))

### Features

* an end-to-end suite on PostgreSQL 19, a JWT verifier, usage always booked as debt, and the API to drive them ([#17](https://github.com/vaam-apps/openbilling-rs/issues/17)) ([f0f2427](https://github.com/vaam-apps/openbilling-rs/commit/f0f24274bafe4fd7a7754bc49cdacf6dfb0abd81))


### Chores

* **skills:** vendor the vpay skills from vaam-apps/vpay-skills ([#10](https://github.com/vaam-apps/openbilling-rs/issues/10)) ([c66c047](https://github.com/vaam-apps/openbilling-rs/commit/c66c047f73ef25dc977bc1c5d32ec28e862b2f7e))

## [0.1.1](https://github.com/vaam-apps/openbilling-rs/compare/v0.1.0...v0.1.1) (2026-11-27)


### Build System

* **release:** release-please, a signed versioned image and a Helm chart on bjw-s common v5 ([#8](https://github.com/vaam-apps/openbilling-rs/issues/8)) ([12211a5](https://github.com/vaam-apps/openbilling-rs/commit/12211a5f87914485180e139fe75808772445fa5d))
