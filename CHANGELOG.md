# Changelog

## [2.0.0](https://github.com/taikoxyz/alethia-reth/compare/v1.5.1...v2.0.0) (2027-01-02)


### ⚠ BREAKING CHANGES

* **evm:** an Etna block with nonzero difficulty is invalid, and Etna blocks are not limited by zk gas.
* **chainspec:** passing `--devnet-unzen-timestamp` fails startup as an unknown argument. `TaikoDevnetConfigExt::clone_with_devnet_unzen_timestamp`, `TAIKO_DEVNET_GENESIS_HASH_SHANGHAI`, and `TaikoNodeExtArgs::devnet_unzen_timestamp` are removed.

### Features

* **block:** build and validate Amsterdam blocks for Etna ([#292](https://github.com/taikoxyz/alethia-reth/issues/292)) ([1abca87](https://github.com/taikoxyz/alethia-reth/commit/1abca87928a2bea261767493cc667afe49e107e5))
* **chainspec:** allow another chain id in the devnet Etna override ([#296](https://github.com/taikoxyz/alethia-reth/issues/296)) ([284fcd7](https://github.com/taikoxyz/alethia-reth/commit/284fcd72b0414d8eba12f6dd85d8bf1100f69038))
* **chainspec:** introduce the anchorless `Etna` fork ([#248](https://github.com/taikoxyz/alethia-reth/issues/248)) ([91ab570](https://github.com/taikoxyz/alethia-reth/commit/91ab570a28abc2f4ca8df3d3528ea56b176332de))
* **evm:** drop Etna zk gas and serve Etna on the stock Engine API ([#288](https://github.com/taikoxyz/alethia-reth/issues/288)) ([1ba8a7f](https://github.com/taikoxyz/alethia-reth/commit/1ba8a7fc09c50ac5582145471c65b287dc20e51c))
* **evm:** enable Glamsterdam execution for Etna ([#291](https://github.com/taikoxyz/alethia-reth/issues/291)) ([69974c5](https://github.com/taikoxyz/alethia-reth/commit/69974c55f45bb4eb3d506ed82f29823ea456f806))
* **evm:** reprice BLAKE2F, MODEXP and cold accounts on Etna ([#300](https://github.com/taikoxyz/alethia-reth/issues/300)) ([aa78c01](https://github.com/taikoxyz/alethia-reth/commit/aa78c015d0936cca2a806a303f5399cdba596ec4))
* **payload:** leave the given-list EIP-7928 item bound to import ([#295](https://github.com/taikoxyz/alethia-reth/issues/295)) ([f022efa](https://github.com/taikoxyz/alethia-reth/commit/f022efafb2517716c692f7c052f17d7e30f7d215))
* **repo:** skip golden touch txs, keep node logs, check withdrawals ([#316](https://github.com/taikoxyz/alethia-reth/issues/316)) ([baf205c](https://github.com/taikoxyz/alethia-reth/commit/baf205c5289fdf51885a340dd9cf5878a98b5a20))
* **rpc:** let the server response limit bound the witness manifest ([#303](https://github.com/taikoxyz/alethia-reth/issues/303)) ([aa1fde8](https://github.com/taikoxyz/alethia-reth/commit/aa1fde8bb91bd6a9deeafe68fbb7c0ad6f5567b8))
* **rpc:** page execution witness code by hash ([#298](https://github.com/taikoxyz/alethia-reth/issues/298)) ([74b8646](https://github.com/taikoxyz/alethia-reth/commit/74b86462e43bcc91d2330c310d54a7f6f46ae1a0))
* **rpc:** reject l1Origin in Etna payload attributes ([#318](https://github.com/taikoxyz/alethia-reth/issues/318)) ([9b4694e](https://github.com/taikoxyz/alethia-reth/commit/9b4694e763e168bf9942772ecef4d1490f8067c2))


### Bug Fixes

* **cli:** write log files only when --log.file.max-files is set ([beecaa7](https://github.com/taikoxyz/alethia-reth/commit/beecaa72814539c3f464206734a283a67dd02a7c))
* **repo:** write log files only when --log.file.max-files is set ([#317](https://github.com/taikoxyz/alethia-reth/issues/317)) ([beecaa7](https://github.com/taikoxyz/alethia-reth/commit/beecaa72814539c3f464206734a283a67dd02a7c))
* **rpc:** look up the Shasta block when a batch maps to a Pacaya block ([#320](https://github.com/taikoxyz/alethia-reth/issues/320)) ([7975632](https://github.com/taikoxyz/alethia-reth/commit/7975632ab574485eed604922a8dead9edf9ca4fa))
* **rpc:** reconcile proof history after a staged-sync reorg ([#315](https://github.com/taikoxyz/alethia-reth/issues/315)) ([f15ab2f](https://github.com/taikoxyz/alethia-reth/commit/f15ab2f7fbfa5d539a178d568c75ee4eee7cfd2b))
* **rpc:** simulate Etna blocks on the parent's beacon root ([#306](https://github.com/taikoxyz/alethia-reth/issues/306)) ([47ae60f](https://github.com/taikoxyz/alethia-reth/commit/47ae60f9a616ff846e0673424f597407809cdad4))


### Chores

* **deps:** upgrade op-reth to v2.12.0 ([#290](https://github.com/taikoxyz/alethia-reth/issues/290)) ([754eb85](https://github.com/taikoxyz/alethia-reth/commit/754eb85fdcfd1cc871c7529009af198cdd6163b0))


### Code Refactoring

* **engine:** make the Etna byte limit a constant, not an attribute ([#283](https://github.com/taikoxyz/alethia-reth/issues/283)) ([7811db1](https://github.com/taikoxyz/alethia-reth/commit/7811db14abd555119b006b09d17ad8bd4f8a8747))
* **evm:** migrate Taiko execution to upstream reth and evm2 ([#311](https://github.com/taikoxyz/alethia-reth/issues/311)) ([951a55c](https://github.com/taikoxyz/alethia-reth/commit/951a55c40eb2063a83ab0b2ac1ad8e71fca2c933))
* **repo:** delete unused and duplicated code ([#313](https://github.com/taikoxyz/alethia-reth/issues/313)) ([c2c2750](https://github.com/taikoxyz/alethia-reth/commit/c2c27508a3ca0f124047d5727694d0247ab44bbd))


### Performance Improvements

* **block:** give the block assembler's noop provider the Taiko chain spec ([#289](https://github.com/taikoxyz/alethia-reth/issues/289)) ([5ede87c](https://github.com/taikoxyz/alethia-reth/commit/5ede87c3f07233a016df302f0b211bbaa94c160e))
* **node:** reuse recovered senders across block build and import ([#319](https://github.com/taikoxyz/alethia-reth/issues/319)) ([a7e37a7](https://github.com/taikoxyz/alethia-reth/commit/a7e37a70ac179ba342ba470f17bdbf02a94c4ecc))
* **payload:** skip the compressed-size check on Etna pool builds ([#305](https://github.com/taikoxyz/alethia-reth/issues/305)) ([ff83444](https://github.com/taikoxyz/alethia-reth/commit/ff83444816f441d5b51a527616cb2b41bcc7e129))


### Workflow

* check Lean zk gas tables against production Rust sources ([#284](https://github.com/taikoxyz/alethia-reth/issues/284)) ([6ccd16f](https://github.com/taikoxyz/alethia-reth/commit/6ccd16f29e2a79982856f89b2f4a7b91a400e616))
* **repo:** remove [@claude](https://github.com/claude) workflow ([#307](https://github.com/taikoxyz/alethia-reth/issues/307)) ([4c76d94](https://github.com/taikoxyz/alethia-reth/commit/4c76d944f1a73e4840d9494e542b63372c0e5c66))
* **repo:** remove the automated Claude PR review ([#297](https://github.com/taikoxyz/alethia-reth/issues/297)) ([f49b7ae](https://github.com/taikoxyz/alethia-reth/commit/f49b7ae8eb8dd45a345f36a53d545279e42ac604))
* **repo:** run release-please with a GitHub App ([#304](https://github.com/taikoxyz/alethia-reth/issues/304)) ([e47a93c](https://github.com/taikoxyz/alethia-reth/commit/e47a93cb782c4671b2736b96a38ddca3e75e549f))
* **repo:** run the merge gatekeeper when a draft gets ready ([#309](https://github.com/taikoxyz/alethia-reth/issues/309)) ([fbbfd07](https://github.com/taikoxyz/alethia-reth/commit/fbbfd07ce24f97ba413ee36b4334e922fd04870b))
* **repo:** run the PR title check on pull_request and on ready ([#286](https://github.com/taikoxyz/alethia-reth/issues/286)) ([4c8a4f7](https://github.com/taikoxyz/alethia-reth/commit/4c8a4f7c4758460ae36c9fdf8543576bd7608cec))
* **repo:** upgrade Node.js to 26.15.1 ([#293](https://github.com/taikoxyz/alethia-reth/issues/293)) ([78cfe37](https://github.com/taikoxyz/alethia-reth/commit/78cfe37d8a158ff4971e474bf3da32853e11e122))
* **repo:** use the shared AI review ([#308](https://github.com/taikoxyz/alethia-reth/issues/308)) ([4143e2e](https://github.com/taikoxyz/alethia-reth/commit/4143e2e17b607f473d4b2dc9b6e10b2029b5aeff))

## [1.5.1](https://github.com/taikoxyz/alethia-reth/compare/v1.5.0...v1.5.1) (2026-11-30)


### Bug Fixes

* **block:** harden Taiko block validation ([#273](https://github.com/taikoxyz/alethia-reth/issues/273)) ([0cb1b31](https://github.com/taikoxyz/alethia-reth/commit/0cb1b3138271fd5c46dc8416042b75c719d9e0a8))


### Chores

* **deps:** bump OP Reth to op-v2.7.0-1 for the proof-history unwind fix ([#267](https://github.com/taikoxyz/alethia-reth/issues/267)) ([58cddc9](https://github.com/taikoxyz/alethia-reth/commit/58cddc993a488ddf168d0d74218a715d13c3449e))
* **evm:** align wide operand accounting ([#269](https://github.com/taikoxyz/alethia-reth/issues/269)) ([f2bee4b](https://github.com/taikoxyz/alethia-reth/commit/f2bee4b8f20d9c54846f922f5e086295732d16c0))
* **repo:** migrate Claude workflows to Sonnet 5.5 ([#271](https://github.com/taikoxyz/alethia-reth/issues/271)) ([73f774e](https://github.com/taikoxyz/alethia-reth/commit/73f774ee470b990aa9f24e4d905ea9f24b0a6943))
* **rpc:** align tx-list witness input limits ([#275](https://github.com/taikoxyz/alethia-reth/issues/275)) ([2cb0ec6](https://github.com/taikoxyz/alethia-reth/commit/2cb0ec6c60b994a171468b72680317272b65df2a))


### Tests

* **evm:** cover length operands on i686 ([#270](https://github.com/taikoxyz/alethia-reth/issues/270)) ([a18536f](https://github.com/taikoxyz/alethia-reth/commit/a18536fcc59964a15754d8a25f7cd2aa1b8b2b5d))
* **repo:** add reference runners for Unzen zk gas conformance ([#266](https://github.com/taikoxyz/alethia-reth/issues/266)) ([fce87ef](https://github.com/taikoxyz/alethia-reth/commit/fce87eff1d7b720852468e566a6df686b5487dbc))


### Workflow

* **docker:** push images with keyless WIF instead of GAR_JSON_KEY ([#274](https://github.com/taikoxyz/alethia-reth/issues/274)) ([01c169a](https://github.com/taikoxyz/alethia-reth/commit/01c169a57ad1fe9299bc46f6e077652fdd4e5331))
* **docker:** re-land keyless WIF login for docker-build.yml ([#279](https://github.com/taikoxyz/alethia-reth/issues/279)) ([f6b79c0](https://github.com/taikoxyz/alethia-reth/commit/f6b79c034c66a9ab9d70113447e34775952c8646))
* **repo:** restore `GAR_JSON_KEY` docker login ([#274](https://github.com/taikoxyz/alethia-reth/issues/274)) ([#276](https://github.com/taikoxyz/alethia-reth/issues/276)) ([c2f19ca](https://github.com/taikoxyz/alethia-reth/commit/c2f19cad7fdede9f47b9f993b85572046203feb1))

## [1.5.0](https://github.com/taikoxyz/alethia-reth/compare/v1.4.1...v1.5.0) (2026-11-06)


### Features

* **block:** expose prover execution observations ([#256](https://github.com/taikoxyz/alethia-reth/issues/256)) ([22548cc](https://github.com/taikoxyz/alethia-reth/commit/22548cc51ce8ba6bf28f4ccfaec1dda47a615808))
* **block:** keep selecting transactions after a zk gas overflow ([#261](https://github.com/taikoxyz/alethia-reth/issues/261)) ([2650cee](https://github.com/taikoxyz/alethia-reth/commit/2650ceea02a7c010540d62ce41daed2889502ea0))
* **evm:** add zkGas shadow pricing runtime ([#253](https://github.com/taikoxyz/alethia-reth/issues/253)) ([37a3366](https://github.com/taikoxyz/alethia-reth/commit/37a3366edda050abc6460bfc0f4c27b242a72f5e))
* **evm:** align zk gas spawn charging ([#239](https://github.com/taikoxyz/alethia-reth/issues/239)) ([99bbcf8](https://github.com/taikoxyz/alethia-reth/commit/99bbcf8b48c2204e79e7976e520d2ba6b2f5f975))
* **node:** wait for reth to persist past the proof-history earliest block before backfilling ([#263](https://github.com/taikoxyz/alethia-reth/issues/263)) ([c874f67](https://github.com/taikoxyz/alethia-reth/commit/c874f6747783181f64d891712eef09c552ff9044))


### Bug Fixes

* **ci:** restrict [@claude](https://github.com/claude) workflow to members and same-repo PRs ([ed4a25d](https://github.com/taikoxyz/alethia-reth/commit/ed4a25dc4044c611ab7626f829d2e8f13a9a8216))
* **repo:** check [@claude](https://github.com/claude) PRs for forks in a read-only job before the secret-bearing job ([322a020](https://github.com/taikoxyz/alethia-reth/commit/322a0202f6af344a4d1b3f9e57e918a4f328d920))
* **repo:** restrict [@claude](https://github.com/claude) workflow to members and same-repo PRs ([#244](https://github.com/taikoxyz/alethia-reth/issues/244)) ([ed4a25d](https://github.com/taikoxyz/alethia-reth/commit/ed4a25dc4044c611ab7626f829d2e8f13a9a8216))
* **repo:** upgrade node.js to patched 22.23.4 ([#258](https://github.com/taikoxyz/alethia-reth/issues/258)) ([b13fb6f](https://github.com/taikoxyz/alethia-reth/commit/b13fb6f6291ca36c303996049471b58b9af1c38e))


### Chores

* **deps:** bump OP Reth to op-v2.6.0-2 ([#264](https://github.com/taikoxyz/alethia-reth/issues/264)) ([2f354e9](https://github.com/taikoxyz/alethia-reth/commit/2f354e9f7dcd7a7e65396761983269e23e339f3f))
* **deps:** bump reth to v2.6.0 ([#252](https://github.com/taikoxyz/alethia-reth/issues/252)) ([32ef37d](https://github.com/taikoxyz/alethia-reth/commit/32ef37d738fd684b84942d83d045766b8d211d6f))
* **repo:** move CI to GitHub-hosted runners ([#250](https://github.com/taikoxyz/alethia-reth/issues/250)) ([b3f68ce](https://github.com/taikoxyz/alethia-reth/commit/b3f68ce727b9c6c28836c333761c0aa649a75a8d))
* **repo:** remove dead arc-runner-set actionlint allowlist ([#254](https://github.com/taikoxyz/alethia-reth/issues/254)) ([90486bb](https://github.com/taikoxyz/alethia-reth/commit/90486bbebe60e25a02eb75e5dab0004eb5a2ae72))
* **repo:** run PR hygiene jobs on GitHub-hosted runners ([#245](https://github.com/taikoxyz/alethia-reth/issues/245)) ([0f4d628](https://github.com/taikoxyz/alethia-reth/commit/0f4d628380d03a5dc53445e4582ddebbc41a7cc6))


### Documentation

* **evm:** document zkGas pricing model ([#255](https://github.com/taikoxyz/alethia-reth/issues/255)) ([d4a45f1](https://github.com/taikoxyz/alethia-reth/commit/d4a45f126cdc373a504911fb3c4366f21f191f0d))


### Code Refactoring

* **block:** remove prover storage wipe metadata ([#257](https://github.com/taikoxyz/alethia-reth/issues/257)) ([f09235e](https://github.com/taikoxyz/alethia-reth/commit/f09235ef68536c6db1fec2c491f14d97975dd706))


### Workflow

* **repo:** check [@claude](https://github.com/claude) PRs for forks in a read-only job ([#247](https://github.com/taikoxyz/alethia-reth/issues/247)) ([322a020](https://github.com/taikoxyz/alethia-reth/commit/322a0202f6af344a4d1b3f9e57e918a4f328d920))
* **repo:** fail the [@claude](https://github.com/claude) gate closed on a missing head SHA ([#249](https://github.com/taikoxyz/alethia-reth/issues/249)) ([b71613d](https://github.com/taikoxyz/alethia-reth/commit/b71613d98ee7aeaa0fc271f19a7c442044e18299))

## [1.4.1](https://github.com/taikoxyz/alethia-reth/compare/v1.4.0...v1.4.1) (2026-09-19)


### Chores

* **repo:** sync Cargo.lock to 1.4.0 and have release-please bump it ([#242](https://github.com/taikoxyz/alethia-reth/issues/242)) ([83a6aa6](https://github.com/taikoxyz/alethia-reth/commit/83a6aa63e60086d52bc4a157b6f8d875a7ad0944))

## [1.4.0](https://github.com/taikoxyz/alethia-reth/compare/v1.3.0...v1.4.0) (2026-08-28)


### Features

* **chainspec:** remove `Masaya` network support ([#237](https://github.com/taikoxyz/alethia-reth/issues/237)) ([4992a91](https://github.com/taikoxyz/alethia-reth/commit/4992a91cfb54014a0de7f2c7e8e5f8c1eb2d1aad))
* **rpc:** reserve anchor zk gas during tx selection ([#233](https://github.com/taikoxyz/alethia-reth/issues/233)) ([02a51ba](https://github.com/taikoxyz/alethia-reth/commit/02a51ba28f758ba34928dc102680af177bbd3fe0))


### Bug Fixes

* **docker:** harden apt.llvm.org bootstrap ([#235](https://github.com/taikoxyz/alethia-reth/issues/235)) ([298b37c](https://github.com/taikoxyz/alethia-reth/commit/298b37cbd0b06df6090da987b9705006af61b529))
* **evm:** derive anchor context for replay-style RPC execution ([#231](https://github.com/taikoxyz/alethia-reth/issues/231)) ([c0bf140](https://github.com/taikoxyz/alethia-reth/commit/c0bf14085962d90e74a6e3ecc889bb4ad4d9cb18))
* **evm:** meter each RPC transact against a fresh zk gas budget ([#232](https://github.com/taikoxyz/alethia-reth/issues/232)) ([f4727ce](https://github.com/taikoxyz/alethia-reth/commit/f4727ce7840a864e9c009b3dfad6d1242f5a442f))


### Chores

* **deps:** bump `reth` to the `v2.4.1` ([#225](https://github.com/taikoxyz/alethia-reth/issues/225)) ([479fe5b](https://github.com/taikoxyz/alethia-reth/commit/479fe5b692331a65b54918df2e5c5e0e9b67a8ca))
* **docker:** bound and retry the apt.llvm.org installer fetch ([#229](https://github.com/taikoxyz/alethia-reth/issues/229)) ([11973e7](https://github.com/taikoxyz/alethia-reth/commit/11973e70335247d104eec634d96db772b20976c8))
* **docker:** retry the apt.llvm.org installer on transient failures ([#234](https://github.com/taikoxyz/alethia-reth/issues/234)) ([50820d8](https://github.com/taikoxyz/alethia-reth/commit/50820d8ac9c67d7bbb8b23ef09a7c0ed57dc808c))


### Reverted Commits

* **evm:** remove the revmc JIT integration ([#227](https://github.com/taikoxyz/alethia-reth/issues/227)) ([#236](https://github.com/taikoxyz/alethia-reth/issues/236)) ([54e9abb](https://github.com/taikoxyz/alethia-reth/commit/54e9abbbc827dc8f6625813d131f20aa8f40636f))

## [1.3.0](https://github.com/taikoxyz/alethia-reth/compare/v1.2.0...v1.3.0) (2026-07-14)


### Features

* **block:** backfill from local executed head + eth_getProof fallback ([#214](https://github.com/taikoxyz/alethia-reth/issues/214)) ([4937e26](https://github.com/taikoxyz/alethia-reth/commit/4937e26eb0ff02a5c584d0cf1dce5576f0a38403))
* **chainspec:** set Mainnet Unzen fork time ([#217](https://github.com/taikoxyz/alethia-reth/issues/217)) ([6c4d199](https://github.com/taikoxyz/alethia-reth/commit/6c4d19979ca632a169627c8463c7452c4b82214c))
* **consensus:** require the exact 7-byte Shasta extraData layout ([#221](https://github.com/taikoxyz/alethia-reth/issues/221)) ([84f4709](https://github.com/taikoxyz/alethia-reth/commit/84f4709dc112cab8334f83e0cc7884870be963cc))
* **rpc:** engine capabilities routing, tx-list gas overflow, and L1-origin row decoding ([#220](https://github.com/taikoxyz/alethia-reth/issues/220)) ([2bc92e6](https://github.com/taikoxyz/alethia-reth/commit/2bc92e66303ff998781f83bbe6c38d4ed4f94064))


### Chores

* **block:** harden proof-history recovery and proof RPCs ([#215](https://github.com/taikoxyz/alethia-reth/issues/215)) ([ab87808](https://github.com/taikoxyz/alethia-reth/commit/ab878083f8adc8e4d05d505b65cb6cfdfba5b177))


### Code Refactoring

* **block:** simplify `TaikoBlockAssembler` and `StoredL1Origin` conversions ([#211](https://github.com/taikoxyz/alethia-reth/issues/211)) ([2c791d8](https://github.com/taikoxyz/alethia-reth/commit/2c791d83843e81828411ca7a4aaadb7f6149983f))
* simplify TaikoBlockAssembler and StoredL1Origin conversions ([2c791d8](https://github.com/taikoxyz/alethia-reth/commit/2c791d83843e81828411ca7a4aaadb7f6149983f))


### Workflow

* **repo:** add gitleaks secret scanning CI gate ([#216](https://github.com/taikoxyz/alethia-reth/issues/216)) ([9926492](https://github.com/taikoxyz/alethia-reth/commit/9926492709db10da9c1fda29b45e93a98dbc6164))

## [1.2.0](https://github.com/taikoxyz/alethia-reth/compare/v1.1.0...v1.2.0) (2026-06-12)


### Features

* **chainspec:** activate Unzen from genesis + drop special zk-gas schedule for Masaya ([#205](https://github.com/taikoxyz/alethia-reth/issues/205)) ([157cefb](https://github.com/taikoxyz/alethia-reth/commit/157cefbe096facc8f2042cf1ffd699820a977fd5))
* **chainspec:** set Hoodi Unzen fork time ([#210](https://github.com/taikoxyz/alethia-reth/issues/210)) ([aa1924a](https://github.com/taikoxyz/alethia-reth/commit/aa1924afe9689687571be889d1b88a19441c6d9d))
* **eth:** gate batch lookup results by network ([#177](https://github.com/taikoxyz/alethia-reth/issues/177)) ([9afd71f](https://github.com/taikoxyz/alethia-reth/commit/9afd71f4ccc3fc17d8e4c6fb0d61025cbaa6f480))
* **evm:** add `TX_INTRINSIC_ZK_GAS` to Unzen zk gas accounting ([#180](https://github.com/taikoxyz/alethia-reth/issues/180)) ([faee735](https://github.com/taikoxyz/alethia-reth/commit/faee735b7386cbdf93839bc070cc693b590408f2))
* **evm:** key zk-gas precompile multipliers by full address ([#201](https://github.com/taikoxyz/alethia-reth/issues/201)) ([4dc60fb](https://github.com/taikoxyz/alethia-reth/commit/4dc60fbca875b7cd9a7ed751db39cc8d15057c5d))
* **evm:** lower modexp zk-gas multiplier to 154 ([#204](https://github.com/taikoxyz/alethia-reth/issues/204)) ([ec1650b](https://github.com/taikoxyz/alethia-reth/commit/ec1650bfc5925af4f763795cfeb7872f9e85813b))
* **evm:** meter `p256verify` zk gas at `163` ([#202](https://github.com/taikoxyz/alethia-reth/issues/202)) ([408ca7c](https://github.com/taikoxyz/alethia-reth/commit/408ca7cd19aad12aaf55e327ef8a332300623159))
* **evm:** meter p256verify (RIP-7212) zk gas at 163 ([408ca7c](https://github.com/taikoxyz/alethia-reth/commit/408ca7cd19aad12aaf55e327ef8a332300623159))
* **evm:** recalibrate Unzen zk gas multipliers ([#187](https://github.com/taikoxyz/alethia-reth/issues/187)) ([7679835](https://github.com/taikoxyz/alethia-reth/commit/7679835db47b3fbb859dd2c73423256fd42ebff5))
* **rpc:** add tx-list execution witness debug RPC ([#189](https://github.com/taikoxyz/alethia-reth/issues/189)) ([04d232c](https://github.com/taikoxyz/alethia-reth/commit/04d232ccadb6800dc5d2ed8eec982f32e7d0c6e9))
* **rpc:** change serde rename to alias for `block_id` and `build_payload_id` ([#186](https://github.com/taikoxyz/alethia-reth/issues/186)) ([e4e09ec](https://github.com/taikoxyz/alethia-reth/commit/e4e09ecdaf93729654c472bf4db5cef7b62f447c))
* **rpc:** change serde rename to alias for block_id and build_payload_args_id ([e4e09ec](https://github.com/taikoxyz/alethia-reth/commit/e4e09ecdaf93729654c472bf4db5cef7b62f447c))


### Bug Fixes

* **block:** validate Unzen header difficulty on the newPayload path ([#208](https://github.com/taikoxyz/alethia-reth/issues/208)) ([4be394a](https://github.com/taikoxyz/alethia-reth/commit/4be394ac1a284bc1bdf89a1e2c30c52c2af334c3))
* **hoodi:** disable unzen fork ([61ca8d0](https://github.com/taikoxyz/alethia-reth/commit/61ca8d0d6d1b324fbcd38a034e6e5689a1ff778e))
* **node:** decouple sidecar from reth exex wal ([#174](https://github.com/taikoxyz/alethia-reth/issues/174)) ([0ed31d9](https://github.com/taikoxyz/alethia-reth/commit/0ed31d96e91b5c7c37ab8a952c01e88ec7349e23))
* **proof-history:** decouple sidecar from reth exex wal ([0ed31d9](https://github.com/taikoxyz/alethia-reth/commit/0ed31d96e91b5c7c37ab8a952c01e88ec7349e23))
* **proof-history:** use on-disk tip for historical init target ([4701f7c](https://github.com/taikoxyz/alethia-reth/commit/4701f7ccc6842eaa4c6e9c6a39970e2fd2181657))
* **rpc:** fail closed on proof-history anchor mismatches ([#207](https://github.com/taikoxyz/alethia-reth/issues/207)) ([2dbf4ba](https://github.com/taikoxyz/alethia-reth/commit/2dbf4ba62b3c6306d9b1fa96bbed82835ed2c354))
* **rpc:** use on-disk tip for historical init target ([#171](https://github.com/taikoxyz/alethia-reth/issues/171)) ([4701f7c](https://github.com/taikoxyz/alethia-reth/commit/4701f7ccc6842eaa4c6e9c6a39970e2fd2181657))


### Chores

* **auth:** increase batch lookup window ([#178](https://github.com/taikoxyz/alethia-reth/issues/178)) ([85ba463](https://github.com/taikoxyz/alethia-reth/commit/85ba463c26a47677ee5ae83afbce5b99c16fee55))
* **block:** stop after finalized zk gas target ([#190](https://github.com/taikoxyz/alethia-reth/issues/190)) ([c242b0d](https://github.com/taikoxyz/alethia-reth/commit/c242b0dbe0c7bfb739d9e1cdc7afb70a91b255f6))
* **chainspec:** disable Hoodi Unzen fork ([#181](https://github.com/taikoxyz/alethia-reth/issues/181)) ([61ca8d0](https://github.com/taikoxyz/alethia-reth/commit/61ca8d0d6d1b324fbcd38a034e6e5689a1ff778e))
* **chainspec:** order hardforks before fork id ([#206](https://github.com/taikoxyz/alethia-reth/issues/206)) ([a8e8ea8](https://github.com/taikoxyz/alethia-reth/commit/a8e8ea836282881bf12fbea6108645f1eefdfd8d))
* **chainspec:** set Hoodi Unzen fork time to `2026-05-21 13:00 UTC` ([#176](https://github.com/taikoxyz/alethia-reth/issues/176)) ([2ebe77c](https://github.com/taikoxyz/alethia-reth/commit/2ebe77c3afaae3992270186d4d026e97b4c62e4c))
* **deps-dev:** sync Cargo.lock to 1.1.0 and drop redundant clones ([#173](https://github.com/taikoxyz/alethia-reth/issues/173)) ([a6782fe](https://github.com/taikoxyz/alethia-reth/commit/a6782fe948f86fdf9b13a2f3f5f1a89f00d1c9c9))
* **evm:** apply canonical BLS12 addresses + CLZ opcode ([#203](https://github.com/taikoxyz/alethia-reth/issues/203)) ([abc9833](https://github.com/taikoxyz/alethia-reth/commit/abc9833208ccf5b9ea5271016ef316d78c000a82))
* sync Cargo.lock to 1.1.0 and drop redundant clones ([a6782fe](https://github.com/taikoxyz/alethia-reth/commit/a6782fe948f86fdf9b13a2f3f5f1a89f00d1c9c9))


### Code Refactoring

* **network:** remove pass-through wrappers and fold component-builder crates ([#209](https://github.com/taikoxyz/alethia-reth/issues/209)) ([ede5c81](https://github.com/taikoxyz/alethia-reth/commit/ede5c817ee5411fdc3944927451fdb594017ac52))
* **node:** remove pass-through wrappers and fold component-builder crates ([ede5c81](https://github.com/taikoxyz/alethia-reth/commit/ede5c817ee5411fdc3944927451fdb594017ac52))


### Performance Improvements

* **evm:** drop `Arc<Mutex<ZkGasMeter>>` from hot path ([#182](https://github.com/taikoxyz/alethia-reth/issues/182)) ([e42910b](https://github.com/taikoxyz/alethia-reth/commit/e42910b4f4e189a9fa32b57b293b5e660afc4e37))
* **evm:** meter zk gas in interpreter path ([#185](https://github.com/taikoxyz/alethia-reth/issues/185)) ([6e17536](https://github.com/taikoxyz/alethia-reth/commit/6e17536f31e7f3d8fcb76e391210c72e64bfbc13))


### Workflow

* **docker-build:** publish taiko-reth alongside alethia-reth ([12553e4](https://github.com/taikoxyz/alethia-reth/commit/12553e4bcdf97196bd079fced618b3e77ee88cd4))
* **repo:** publish taiko-reth alongside alethia-reth ([#179](https://github.com/taikoxyz/alethia-reth/issues/179)) ([12553e4](https://github.com/taikoxyz/alethia-reth/commit/12553e4bcdf97196bd079fced618b3e77ee88cd4))


### Reverted Commits

* **block:** stop after finalized zk gas target ([#190](https://github.com/taikoxyz/alethia-reth/issues/190)) ([#193](https://github.com/taikoxyz/alethia-reth/issues/193)) ([26077f1](https://github.com/taikoxyz/alethia-reth/commit/26077f125130aa23ab03f376929250d93a21a835))

## [1.1.0](https://github.com/taikoxyz/alethia-reth/compare/v1.0.0...v1.1.0) (2026-04-28)


### Features

* add `StoredL1OriginTable` table ([c81b0a2](https://github.com/taikoxyz/alethia-reth/commit/c81b0a2a1ec44d98207e272801bb89fd730acfdb))
* add Auth RPCs ([e9b4dd6](https://github.com/taikoxyz/alethia-reth/commit/e9b4dd60979197490318eb424b1aa27f05309375))
* add tx_pool_content_with_min_tip ([79cde25](https://github.com/taikoxyz/alethia-reth/commit/79cde25c37d641205f7fb1188c35e27789c69404))
* **block:** add derived block prover execution helper ([#164](https://github.com/taikoxyz/alethia-reth/issues/164)) ([be5b434](https://github.com/taikoxyz/alethia-reth/commit/be5b43415fb194d53b6be7db5382f026503a248e))
* **block:** add zlib guard for DA size limit ([#98](https://github.com/taikoxyz/alethia-reth/issues/98)) ([008f71a](https://github.com/taikoxyz/alethia-reth/commit/008f71acbdf7e16cc9c001f106e1210c64605e82))
* **block:** update Uzen headers to set zero blob gas fields ([#146](https://github.com/taikoxyz/alethia-reth/issues/146)) ([89b457d](https://github.com/taikoxyz/alethia-reth/commit/89b457d3ba965a783483882fff6756f60ed45765))
* **block:** use `load_cache_account` to load `TAIKO_GOLDEN_TOUCH_ADDRESS` account ([011d72f](https://github.com/taikoxyz/alethia-reth/commit/011d72f7aa0862a0867a2ff8d35d9a73be1bce1a))
* **chainspec:** add Taiko Masaya network support ([#112](https://github.com/taikoxyz/alethia-reth/issues/112)) ([e94302c](https://github.com/taikoxyz/alethia-reth/commit/e94302ce89f73c845f27194b20f2e9faedf7b9c6))
* **chainspec:** add Uzen fork (timestamp-based), map to `OSAKA`, and no blob transaction ([#115](https://github.com/taikoxyz/alethia-reth/issues/115)) ([dd2d4b5](https://github.com/taikoxyz/alethia-reth/commit/dd2d4b5974d43f652f785e4b69b1e56417c3f853))
* **chainspec:** changes for moving bond to L1 ([#81](https://github.com/taikoxyz/alethia-reth/issues/81)) ([1690b37](https://github.com/taikoxyz/alethia-reth/commit/1690b37a79c545d1f39deeb6f8fee5d1750c8415))
* **chainspec:** check Shasta activation based on timestamp ([#49](https://github.com/taikoxyz/alethia-reth/issues/49)) ([361bbdf](https://github.com/taikoxyz/alethia-reth/commit/361bbdfe9028477ccd1bf95ac9d16c46a7cc6337))
* **chainspec:** differentiate block limit by network — Masaya 1B, others 100M ([#170](https://github.com/taikoxyz/alethia-reth/issues/170)) ([7e8ee81](https://github.com/taikoxyz/alethia-reth/commit/7e8ee81300ef5809e083941a3b00cdf482aaab4a))
* **chainspec:** improve chainspec pkg ([730faa9](https://github.com/taikoxyz/alethia-reth/commit/730faa93aab904655317e6495d99b4b6a1ef63b6))
* **chainspec:** introduce `devnet_shasta_timestamp` flag && update `anchorV4` selector ([#51](https://github.com/taikoxyz/alethia-reth/issues/51)) ([3d4332c](https://github.com/taikoxyz/alethia-reth/commit/3d4332c94380974771076d9bf2f6004e849bfd81))
* **chainspec:** introduce `TaikoExecutorSpec` trait ([#29](https://github.com/taikoxyz/alethia-reth/issues/29)) ([50d81fd](https://github.com/taikoxyz/alethia-reth/commit/50d81fda88fda7b15e5b6351e1f7115f522af6a1))
* **chainspec:** introduce `TaikoHardforks` trait ([fcb5e4e](https://github.com/taikoxyz/alethia-reth/commit/fcb5e4e89149ecb39b75014271f986ce99d67b30))
* **chainspec:** introduce `TaikoSpecId` ([#48](https://github.com/taikoxyz/alethia-reth/issues/48)) ([fabe734](https://github.com/taikoxyz/alethia-reth/commit/fabe734c01182cda6e0c0ef5ad81a08b1cd2e17d))
* **chainspec:** introduce Hekla testnet chainspec ([e83b5d0](https://github.com/taikoxyz/alethia-reth/commit/e83b5d0bec4b9b54da1eb92e012fa1a9e4fb2273))
* **chainspec:** remove London check from Shasta activation checks ([#53](https://github.com/taikoxyz/alethia-reth/issues/53)) ([8660384](https://github.com/taikoxyz/alethia-reth/commit/8660384688e11ae85aa9defd3fb499464eb7bcc3))
* **chainspec:** update devnet genesis JSON ([#14](https://github.com/taikoxyz/alethia-reth/issues/14)) ([2e9b37c](https://github.com/taikoxyz/alethia-reth/commit/2e9b37c9aa5bc3de19eba675a5e62ed416770f71))
* **chainspec:** update devnet genesis json ([#52](https://github.com/taikoxyz/alethia-reth/issues/52)) ([89831d1](https://github.com/taikoxyz/alethia-reth/commit/89831d1ddbe0cb9b187ef012175237775f6e31a2))
* **chainspec:** update devnet genesis JSON ([#63](https://github.com/taikoxyz/alethia-reth/issues/63)) ([bda7c4a](https://github.com/taikoxyz/alethia-reth/commit/bda7c4a4d1dfc60b612beb01e53a1a640611c315))
* **chainspec:** update devnet genesis JSON ([#74](https://github.com/taikoxyz/alethia-reth/issues/74)) ([6fa1e25](https://github.com/taikoxyz/alethia-reth/commit/6fa1e25c5f55016f6d73213147ffa337d54b7749))
* **chainspec:** update devnet genesis JSON ([#75](https://github.com/taikoxyz/alethia-reth/issues/75)) ([ad01127](https://github.com/taikoxyz/alethia-reth/commit/ad011273c05d05fd034f2957cd5c6f46003f6d07))
* **chainspec:** update devnet genesis JSON ([#76](https://github.com/taikoxyz/alethia-reth/issues/76)) ([3366970](https://github.com/taikoxyz/alethia-reth/commit/336697077754eef59f9916b9e7843301686c483f))
* **chainspec:** update devnet genesis JSON ([#77](https://github.com/taikoxyz/alethia-reth/issues/77)) ([f87699f](https://github.com/taikoxyz/alethia-reth/commit/f87699fc736caeb59d87be1e3170fecf15a3cc6f))
* **chainspec:** update devnet Shasta fork height to `10` ([#20](https://github.com/taikoxyz/alethia-reth/issues/20)) ([79a5fa1](https://github.com/taikoxyz/alethia-reth/commit/79a5fa1aac1ed165d343f738bc9cd61c5a4a40ec))
* **chainspec:** update mainnet Shasta timestamp ([#127](https://github.com/taikoxyz/alethia-reth/issues/127)) ([6615755](https://github.com/taikoxyz/alethia-reth/commit/6615755c1c2e62e32b5c0428863ec950783f101e))
* **claude:** fix claude workflow and add taiko-reth-developer agent ([#46](https://github.com/taikoxyz/alethia-reth/issues/46)) ([b329d93](https://github.com/taikoxyz/alethia-reth/commit/b329d9359315ea6fae413416f31a16a4fcc5729a))
* **cli:** improve `cli` pkg comments ([e3cf865](https://github.com/taikoxyz/alethia-reth/commit/e3cf8655773fe2ebcaa2df2e3ca3fd10bee1afc1))
* **cli:** rename devnet Uzen override ([#151](https://github.com/taikoxyz/alethia-reth/issues/151)) ([d337d5c](https://github.com/taikoxyz/alethia-reth/commit/d337d5c6f34e3001415a56c972386f1509d3ee05))
* **consensus:** add first post-genesis block check in `calculate_next_block_eip4396_base_fee` ([#61](https://github.com/taikoxyz/alethia-reth/issues/61)) ([40dbd81](https://github.com/taikoxyz/alethia-reth/commit/40dbd81ab149fd3ecf3b6ac51b7534e35b8e4828))
* **consensus:** add Shasta EOP flag and remove batch-to-last-block DB mapping ([#99](https://github.com/taikoxyz/alethia-reth/issues/99)) ([cf52f4c](https://github.com/taikoxyz/alethia-reth/commit/cf52f4cdf253a29cc357b6ae1f57b6702ef9736c))
* **consensus:** changes based on protocol [#20413](https://github.com/taikoxyz/alethia-reth/issues/20413) ([#44](https://github.com/taikoxyz/alethia-reth/issues/44)) ([28d7473](https://github.com/taikoxyz/alethia-reth/commit/28d7473d7380f5972dab6b8644416cbd97584c19))
* **consensus:** fix an issue in `validate_header_against_parent` ([#62](https://github.com/taikoxyz/alethia-reth/issues/62)) ([b571c20](https://github.com/taikoxyz/alethia-reth/commit/b571c20e97b21bc9d58e2e1bd51eac63fbd18a21))
* **consensus:** improve `anchor` selector constants ([#52](https://github.com/taikoxyz/alethia-reth/issues/52)) ([fdbe004](https://github.com/taikoxyz/alethia-reth/commit/fdbe004ae6381e0c27095543cd14c49238f87a81))
* **consensus:** improve `EIP-4396` calculation ([#32](https://github.com/taikoxyz/alethia-reth/issues/32)) ([569500d](https://github.com/taikoxyz/alethia-reth/commit/569500dd7e6a17445122507dd65c22d157c6ee4f))
* **consensus:** introduce `Shasta` hardfork ([#3](https://github.com/taikoxyz/alethia-reth/issues/3)) ([01d1262](https://github.com/taikoxyz/alethia-reth/commit/01d12620a873ab386255cb7d5514e811ce0a451c))
* **consensus:** introduce `validate_against_parent_eip4936_base_fee` check ([8d50d47](https://github.com/taikoxyz/alethia-reth/commit/8d50d478301cb15121153bfb3c5c68c132868a75))
* **consensus:** introduce `validate_anchor_transaction_in_block` for `TaikoBeaconConsensus` ([#47](https://github.com/taikoxyz/alethia-reth/issues/47)) ([c22afcb](https://github.com/taikoxyz/alethia-reth/commit/c22afcb12fbde4ffc69151aced0a2b8551c09b85))
* **consensus:** introduce protocol `MIN_BASE_FEE` and `MAX_BASE_FEE` for Shasta blocks ([#46](https://github.com/taikoxyz/alethia-reth/issues/46)) ([9556014](https://github.com/taikoxyz/alethia-reth/commit/95560140030697d31a6a7e067b90977ba5417779))
* **consensus:** parameterize EIP-4396 min base fee clamp and set Mainnet floor to `0.01` Gwei ([#113](https://github.com/taikoxyz/alethia-reth/issues/113)) ([e0dec6f](https://github.com/taikoxyz/alethia-reth/commit/e0dec6fe87490d2b0ca6d5bd8858e12c2a17b29a))
* **consensus:** remove the latest `anchorV4` change introduced in protocol [#20304](https://github.com/taikoxyz/alethia-reth/issues/20304) ([#59](https://github.com/taikoxyz/alethia-reth/issues/59)) ([0e22cd5](https://github.com/taikoxyz/alethia-reth/commit/0e22cd5ac469508d5c2ef377f1f51c4696946471))
* **consensus:** update `anchorV4` based on protocol [#20304](https://github.com/taikoxyz/alethia-reth/issues/20304) ([#58](https://github.com/taikoxyz/alethia-reth/issues/58)) ([14b1a5f](https://github.com/taikoxyz/alethia-reth/commit/14b1a5ffb6262ef8cfc7405f1461e947b6236bf5))
* **consensus:** update `anchorV4` selector for sequential proving design && update devnet genesis json ([#73](https://github.com/taikoxyz/alethia-reth/issues/73)) ([e07c13f](https://github.com/taikoxyz/alethia-reth/commit/e07c13fc011798adfa5436f24646b7305337cdf3))
* **db:** improve `StoredL1Origin` `Compact` impl ([444f922](https://github.com/taikoxyz/alethia-reth/commit/444f9228eda60d3602afa47458a85503461dad28))
* **dep:** bump `reth` to `v1.7.0` and simplify type signature ([#7](https://github.com/taikoxyz/alethia-reth/issues/7)) ([deb36fe](https://github.com/taikoxyz/alethia-reth/commit/deb36fe56998a5f0b2371c7760e9ead1e371f90a))
* **eth:** introduce `tx.commit` after db operation ([4683302](https://github.com/taikoxyz/alethia-reth/commit/4683302329337115ea47e25ead9a3e8326abc35f))
* **evm:** better `extra_execution_ctx` error handling ([ef4707c](https://github.com/taikoxyz/alethia-reth/commit/ef4707c3055dca0f6f56e9374c4d8606f5342759))
* **evm:** improve `Anchor` checks in handler ([#36](https://github.com/taikoxyz/alethia-reth/issues/36)) ([eec6204](https://github.com/taikoxyz/alethia-reth/commit/eec6204905c60e1e298d478a738065a1c2d44d9f))
* **evm:** improve `Anchor` transaction checks ([#35](https://github.com/taikoxyz/alethia-reth/issues/35)) ([89e9918](https://github.com/taikoxyz/alethia-reth/commit/89e9918c3151b817bdbeea33d60e1b3a5cc73016))
* **evm:** improve `Handler` ([efa9909](https://github.com/taikoxyz/alethia-reth/commit/efa9909e353603494c9de04f4df6dab415b10038))
* **evm:** improve `validate_against_state_and_deduct_caller` ([#19](https://github.com/taikoxyz/alethia-reth/issues/19)) ([9aee6fc](https://github.com/taikoxyz/alethia-reth/commit/9aee6fc3c262fd7e51d51e34af8f0459ff6890c1))
* **evm:** improve anchor transaction handling ([95f4403](https://github.com/taikoxyz/alethia-reth/commit/95f44034578a1b17194ce1403e91d35defc50379))
* **evm:** improve nonce checks in `reimburse_caller` ([#34](https://github.com/taikoxyz/alethia-reth/issues/34)) ([4205639](https://github.com/taikoxyz/alethia-reth/commit/420563922f8201228c091ab564f5bb9b909bb093))
* **evm:** introduce `extra_execution_ctx` ([31c8caa](https://github.com/taikoxyz/alethia-reth/commit/31c8caa38954cd7797aba4a3344ce9d45c0aaab4))
* **evm:** introduce more `inline` methods ([c8cbf3c](https://github.com/taikoxyz/alethia-reth/commit/c8cbf3cf44b1716928cb83712431fe2e3052f888))
* **evm:** introduce ZKGas in Uzen fork ([#134](https://github.com/taikoxyz/alethia-reth/issues/134)) ([dfbe4c7](https://github.com/taikoxyz/alethia-reth/commit/dfbe4c7769c8115f06a5e9f96c910f07f9dbb57b))
* **evm:** more updates for `EvmHandler` to align the `taiko-geth` checks ([#20](https://github.com/taikoxyz/alethia-reth/issues/20)) ([62f6e39](https://github.com/taikoxyz/alethia-reth/commit/62f6e3938c2fd26e473224b8571cdc256905f7bc))
* **evm:** record anchor witness accounts for `raiko2` ([#161](https://github.com/taikoxyz/alethia-reth/issues/161)) ([68d921e](https://github.com/taikoxyz/alethia-reth/commit/68d921ee176eb3834bd531764c2b09fbf0ed2730))
* **evm:** remove some unused code ([bbd7340](https://github.com/taikoxyz/alethia-reth/commit/bbd73403689d3f9c36706fcb8785bee5b96c7518))
* **executor:** add `execute_block` method with transaction validation for `prover` ([#58](https://github.com/taikoxyz/alethia-reth/issues/58)) ([ba2835f](https://github.com/taikoxyz/alethia-reth/commit/ba2835fd0e6f0bac37ee1430e7804843bce0991e))
* **factory:** decode `basefee_share_pctg` from `extra_data` ([23fd33e](https://github.com/taikoxyz/alethia-reth/commit/23fd33e9caa6ecc8eb00cc06dcbb07e8a0e15145))
* fix compiler error ([a68be33](https://github.com/taikoxyz/alethia-reth/commit/a68be33f3507813248ba79c651dcfc978607173c))
* implement `add_ons` later ([ad3bd4c](https://github.com/taikoxyz/alethia-reth/commit/ad3bd4cf3e11dbc5c264b485406c6b0b7b5df447))
* implement `PayloadBuilder` ([6f469c2](https://github.com/taikoxyz/alethia-reth/commit/6f469c23d517b9413ad22611986ad22836043796))
* implement `PayloadBuilderAttributes` ([c4ab8c0](https://github.com/taikoxyz/alethia-reth/commit/c4ab8c0c926dd266f485ac8a040198fb334b8c80))
* implement `taiko_payload` ([507161b](https://github.com/taikoxyz/alethia-reth/commit/507161befbdd32b1ee521c40aa007acc8a4b44e0))
* implement DebugNode for TaikoNode ([a16fb96](https://github.com/taikoxyz/alethia-reth/commit/a16fb9601f29fd31485648a498ea09521502257f))
* implement TaikoAddOns ([52600b1](https://github.com/taikoxyz/alethia-reth/commit/52600b1cbdddf378f9842e14e7a53a7741f97e9a))
* improve block assembler ([8e7049a](https://github.com/taikoxyz/alethia-reth/commit/8e7049a032b1a676035a696966b7e3e06eb6c12c))
* improve engine API ([6045379](https://github.com/taikoxyz/alethia-reth/commit/6045379564e6b38479811962ca9197af5823d165))
* improve TaikoPayloadBuilder ([3d900d1](https://github.com/taikoxyz/alethia-reth/commit/3d900d1c3766436b65a494f7a04f64b3efecae25))
* initial commit ([70f7ebb](https://github.com/taikoxyz/alethia-reth/commit/70f7ebbff5761d96136d816b32e64f56904a3a88))
* introduce `chainspec` ([6c40ccc](https://github.com/taikoxyz/alethia-reth/commit/6c40ccce0cdff98998bb0ca2042c1095b83b1ad1))
* introduce `cli` package ([ebae161](https://github.com/taikoxyz/alethia-reth/commit/ebae16187355d108cf58ee4249ba8e9ddf23dbcb))
* introduce `cli` package ([70bd39d](https://github.com/taikoxyz/alethia-reth/commit/70bd39d74d46fa64ba0c719ca404c7befa8d116c))
* introduce `COMPRESSION_ESTIMATION_SAFTY_COEF` ([95da36c](https://github.com/taikoxyz/alethia-reth/commit/95da36cd67f5ac4b3938b47ff12dec22a7eebd74))
* introduce `TaikoApiError::GethNotFound ` ([52168f4](https://github.com/taikoxyz/alethia-reth/commit/52168f4638f8dbdf4ff92dc4b3885b2a98be5464))
* introduce `TaikoBlockExecutor` ([694d0d1](https://github.com/taikoxyz/alethia-reth/commit/694d0d1f5bc43e89f6e7c4fb43c8b41925e6f536))
* introduce `TaikoChainSpec` ([34ec64e](https://github.com/taikoxyz/alethia-reth/commit/34ec64eba0bf397b555bb967f3cf33a09bca3831))
* introduce `TaikoChainSpecParser` ([5762ee6](https://github.com/taikoxyz/alethia-reth/commit/5762ee6533780ae57a14c1318d91102214cad728))
* introduce `TaikoConsensusBuilder` ([b4fc3aa](https://github.com/taikoxyz/alethia-reth/commit/b4fc3aab1e7e444df200fd81bee2fc94006e85df))
* introduce `TaikoEngineApiBuilder` ([fd8042c](https://github.com/taikoxyz/alethia-reth/commit/fd8042cd910239c3b127fde188822798ebda2354))
* introduce `TaikoEthApi` ([f9ba4e2](https://github.com/taikoxyz/alethia-reth/commit/f9ba4e2f31ba12467ba887f501a97520a2892b14))
* introduce `TaikoExecutionData` ([1706435](https://github.com/taikoxyz/alethia-reth/commit/1706435281d1219c2d61a300430510595b19bdb3))
* introduce `TaikoNextBlockEnvAttributes` ([9059378](https://github.com/taikoxyz/alethia-reth/commit/905937838f3d4d38e0ef698b2d7c23278033dff4))
* introduce consensus validation ([c1e4f72](https://github.com/taikoxyz/alethia-reth/commit/c1e4f7294617abe50daffc8ec26ed78623da0d22))
* introduce devnet json ([23cbd80](https://github.com/taikoxyz/alethia-reth/commit/23cbd8004a86c40b70e3cd019a711dd9e6fac973))
* introduce TaikoChainSpec ([d04ad7d](https://github.com/taikoxyz/alethia-reth/commit/d04ad7d6997bc1054e3cba8c9b84e152bca090b8))
* introduce TaikoExtApi ([0ac9836](https://github.com/taikoxyz/alethia-reth/commit/0ac983690fab09808605d997d651e803cf3459cb))
* **payload:** add blob size limit check in new mode block building ([#93](https://github.com/taikoxyz/alethia-reth/issues/93)) ([3e0fdad](https://github.com/taikoxyz/alethia-reth/commit/3e0fdad9b9fbf7f6550c7209185fd6623468452c))
* **payload:** align Engine API block build flow and drop redundant txlist prebuild ([#89](https://github.com/taikoxyz/alethia-reth/issues/89)) ([a3732d3](https://github.com/taikoxyz/alethia-reth/commit/a3732d3ca6a473ce96274e58d26bdef75ad2befe))
* **payload:** compatibility changes for `TaikoExecutionData` ([ba3ea3d](https://github.com/taikoxyz/alethia-reth/commit/ba3ea3d462ffb76e4cfa7e344787d75f7ea6178c))
* **payload:** improve `withdrawals` checks ([dabec5e](https://github.com/taikoxyz/alethia-reth/commit/dabec5e7c2a584b453037507d6873b5c5aa30ca6))
* **payload:** make `payload_id_taiko` public ([#92](https://github.com/taikoxyz/alethia-reth/issues/92)) ([5137cd8](https://github.com/taikoxyz/alethia-reth/commit/5137cd8aa1a5c1602bd61b0851211dfdf5913c3b))
* **payload:** use `alloy_primitives::Bytes` ([6a11c4a](https://github.com/taikoxyz/alethia-reth/commit/6a11c4a91376bb409fe898cbdb68790ebd56411e))
* remove an unused file ([2554523](https://github.com/taikoxyz/alethia-reth/commit/25545238d032f7bdad9440980cb24924f9cfedf8))
* rename some crates ([a3cccc0](https://github.com/taikoxyz/alethia-reth/commit/a3cccc0dd6cb76a0b82f929d82db1a7199c247eb))
* **repo:** always use `alethia-reth` as package name ([94ac428](https://github.com/taikoxyz/alethia-reth/commit/94ac4281752e68b8f135c23a083b7c4d05ffa6ca))
* **repo:** bump `reth` dependency to `v1.10.0` ([#91](https://github.com/taikoxyz/alethia-reth/issues/91)) ([2d6587c](https://github.com/taikoxyz/alethia-reth/commit/2d6587c91c7857144a047b5cf9b011510609b2c8))
* **repo:** bump `reth` dependency to `v1.9.3` ([#64](https://github.com/taikoxyz/alethia-reth/issues/64)) ([6ff4dea](https://github.com/taikoxyz/alethia-reth/commit/6ff4dea33acf33851d1c5d320d064c5bd4ad1d50))
* **repo:** improve error handling ([bcb6a0b](https://github.com/taikoxyz/alethia-reth/commit/bcb6a0b76ea996cd7891f1cae195e8e3169e88b6))
* **rpc:** add proof-history witness and proof path ([#167](https://github.com/taikoxyz/alethia-reth/issues/167)) ([a78d361](https://github.com/taikoxyz/alethia-reth/commit/a78d361ee8c0aa2b31fc35cff6304f98d9db0e2c))
* **rpc:** align `RpcL1Origin` signature serde ([#132](https://github.com/taikoxyz/alethia-reth/issues/132)) ([fe78eb3](https://github.com/taikoxyz/alethia-reth/commit/fe78eb3bda2f73f4713ee7868024ade9b6f2a717))
* **rpc:** align `taikoAuth` batch lookup behavior with `taiko-geth` ([#114](https://github.com/taikoxyz/alethia-reth/issues/114)) ([14b6eef](https://github.com/taikoxyz/alethia-reth/commit/14b6eeffcebe7be68d0603665872c32c3b0e2ffc))
* **rpc:** cap batch lookback and return explicit lookback-exceeded error ([#101](https://github.com/taikoxyz/alethia-reth/issues/101)) ([e507512](https://github.com/taikoxyz/alethia-reth/commit/e5075126189949ba6ae6a8082f08aaa0352c7f52))
* **rpc:** changes based on `taiko-geth` [#451](https://github.com/taikoxyz/alethia-reth/issues/451) ([#21](https://github.com/taikoxyz/alethia-reth/issues/21)) ([106ac23](https://github.com/taikoxyz/alethia-reth/commit/106ac234121ff5790e2856b469393d675f18f134))
* **rpc:** derive proposal scan head from head L1 origin ([#100](https://github.com/taikoxyz/alethia-reth/issues/100)) ([3f2d51d](https://github.com/taikoxyz/alethia-reth/commit/3f2d51d28e57f69d97ea5a2cc090b23fbeb8ce19))
* **rpc:** implement `txPoolContentWithMinTip` API ([c6e83ef](https://github.com/taikoxyz/alethia-reth/commit/c6e83efbf46e1c1b8d3902cb8dd4d95c012b8651))
* **rpc:** improve `TaikoEngineApi` APIs ([d527ff9](https://github.com/taikoxyz/alethia-reth/commit/d527ff9f9b7b684ec902e6f39b44e7509a4c81ea))
* **rpc:** improve block hash fetching ([b2ecf0d](https://github.com/taikoxyz/alethia-reth/commit/b2ecf0de1a135b64a31f471e5b5fc8108254a97f))
* **rpc:** improve state provider error handling ([4b30a6b](https://github.com/taikoxyz/alethia-reth/commit/4b30a6b39972e1c5c4bfd794e20809facd152053))
* **rpc:** introduce `find_last_block_number_by_batch_id` ([#12](https://github.com/taikoxyz/alethia-reth/issues/12)) ([d822c4b](https://github.com/taikoxyz/alethia-reth/commit/d822c4b03e6251456665a359791999c7fcee6d25))
* **rpc:** introduce `taiko_lastBlockIDByBatchID` RPC method ([#56](https://github.com/taikoxyz/alethia-reth/issues/56)) ([d1f8a02](https://github.com/taikoxyz/alethia-reth/commit/d1f8a02af0e8311ceb3d17b415076840699d5de3))
* **rpc:** introduce `taiko_setBatchToLastBlock` and `taiko_lastL1OriginByBatchID` RPC methods for Shasta protocol ([#11](https://github.com/taikoxyz/alethia-reth/issues/11)) ([4338b00](https://github.com/taikoxyz/alethia-reth/commit/4338b00fdd54f746d1337849eb49b39c10ef2489))
* **rpc:** introduce `taikoAuth_setL1OriginSignature` RPC ([e7c163a](https://github.com/taikoxyz/alethia-reth/commit/e7c163a04d7938c99f6e159f8a914bbca07e56a1))
* **rpc:** introduce auth api `taikoAuth_lastCertainBlockIDByBatchID` ([#135](https://github.com/taikoxyz/alethia-reth/issues/135)) ([d25fa88](https://github.com/taikoxyz/alethia-reth/commit/d25fa8823b766f0f66c0ee272a0460cfa0e3afec))
* **rpc:** make `signature_hex_serde` public ([#133](https://github.com/taikoxyz/alethia-reth/issues/133)) ([432362e](https://github.com/taikoxyz/alethia-reth/commit/432362e14ee69d6b1affb5ba3108cd62e2b2e7dd))
* **rpc:** move batch lookup RPCs to `taikoAuth` and align with `taiko-geth` ([#103](https://github.com/taikoxyz/alethia-reth/issues/103)) ([41fac9f](https://github.com/taikoxyz/alethia-reth/commit/41fac9fd014a9944439aa2c2fbae56f9f1a627f3))
* **rpc:** persist Shasta batch-to-last-block on forkchoice update ([#149](https://github.com/taikoxyz/alethia-reth/issues/149)) ([8c8ecf1](https://github.com/taikoxyz/alethia-reth/commit/8c8ecf1799ffcab88670aa6ad5271d341d089f93))
* **rpc:** remove an unnecessary constant `COMPRESSION_ESTIMATION_SAFETY_COEF` ([#51](https://github.com/taikoxyz/alethia-reth/issues/51)) ([5e336ee](https://github.com/taikoxyz/alethia-reth/commit/5e336ee002817bbebb9edc428b137dd34e363514))
* **rpc:** rename `L1Origin` to `RpcL1Origin` ([f6194c1](https://github.com/taikoxyz/alethia-reth/commit/f6194c164b48cef64c967c4057f9ed3eb194bf03))
* **rpc:** return U256 from `setBatchToLastBlock` for taiko-geth parity ([#147](https://github.com/taikoxyz/alethia-reth/issues/147)) ([da3b9b8](https://github.com/taikoxyz/alethia-reth/commit/da3b9b8bc7e53e719a44ddd2ae87ad5d1fb0b791))
* **rpc:** update `anchorV4` params decoder ([#57](https://github.com/taikoxyz/alethia-reth/issues/57)) ([12fadbe](https://github.com/taikoxyz/alethia-reth/commit/12fadbe0909a12be09a906a340733e7afcfe7c83))
* **rpc:** update Uzen `getPayloadV2` to round-trip `header.difficulty` through `blockValue` ([#145](https://github.com/taikoxyz/alethia-reth/issues/145)) ([38c89c9](https://github.com/taikoxyz/alethia-reth/commit/38c89c9bb979ae915a940cedb0d5f76f2bb82612))
* **rpc:** use `GethNotFound` when no item found in database ([8a08ed2](https://github.com/taikoxyz/alethia-reth/commit/8a08ed2fa8a6691fe7798991120ecd102448dc7b))
* **taiko:** introduce auth api `taikoAuth_lastCertainL1OriginByBatchID` ([#136](https://github.com/taikoxyz/alethia-reth/issues/136)) ([1a60419](https://github.com/taikoxyz/alethia-reth/commit/1a60419a419d3cb38a8e68581391b2615f0fa0c3))
* two more impls ([75e9d8c](https://github.com/taikoxyz/alethia-reth/commit/75e9d8c834e1c5ae163327d43b809a6fcb49343d))
* update `build_evm` ([e120516](https://github.com/taikoxyz/alethia-reth/commit/e120516763fb786a7219196a35d700680e3ec5f6))
* update `TaikoEngineApi` ([8b40007](https://github.com/taikoxyz/alethia-reth/commit/8b400076fbef3202d5cfb34cab2c43b7ad5c677f))
* update `TaikoEngineValidator` ([c7602e0](https://github.com/taikoxyz/alethia-reth/commit/c7602e060644eaa6b2976c624e7a4e78fbf6837b))
* update evm creation ([b45c339](https://github.com/taikoxyz/alethia-reth/commit/b45c33904910a75010e8d9710a5cd8cdfc116edb))
* update execution ([8ddcaec](https://github.com/taikoxyz/alethia-reth/commit/8ddcaec83139b50981529bded6ec5ad76aca4456))
* update factory ([8e69190](https://github.com/taikoxyz/alethia-reth/commit/8e691907457563c0bb2e5f3ab43b750ab0321f7e))
* update fork_choice_updated_v2 ([8a07146](https://github.com/taikoxyz/alethia-reth/commit/8a07146ed7477999a079a6ffdc058c6667989931))
* update l1Origin APIs ([5be6c89](https://github.com/taikoxyz/alethia-reth/commit/5be6c890d0515f5f1fe1b02348f6777d4bd930a3))
* update lib.rs ([7f827ba](https://github.com/taikoxyz/alethia-reth/commit/7f827ba009a1b00b2697f639a742def31a4c0e3e))
* update namespace ([7d78977](https://github.com/taikoxyz/alethia-reth/commit/7d78977b208dc097a6083774fed697519a99d347))
* update payload ([f075fb5](https://github.com/taikoxyz/alethia-reth/commit/f075fb5e530cd9d5a4950b8a60a49dbeb751d060))
* update payload id ([b33b05b](https://github.com/taikoxyz/alethia-reth/commit/b33b05b7408a89abcd6da3d2ac49fbff2e3a407b))
* update payload input ([fa40bc2](https://github.com/taikoxyz/alethia-reth/commit/fa40bc2b6cb728ed6572be5d3d377be95a0a34e4))
* update Provider ([107b1b1](https://github.com/taikoxyz/alethia-reth/commit/107b1b1f7a924f4896a069d2bad0960997299fee))
* update TaikoAddOns ([a657e13](https://github.com/taikoxyz/alethia-reth/commit/a657e13277f097a48649683e2020f47e690815a7))
* use `BuildOutcome::Freeze` for payload builder ([ef116f6](https://github.com/taikoxyz/alethia-reth/commit/ef116f65699e79a2f2316fd7380f948ad578117a))
* use `TaikoEngineApiServer` trait ([f4aec97](https://github.com/taikoxyz/alethia-reth/commit/f4aec97c659bff26ffb17928776776ae59a85ae6))
* use `TaikoPayloadBuilderBuilder` ([4234a29](https://github.com/taikoxyz/alethia-reth/commit/4234a29f2887377768a03c89a24e2c1a8370f7e6))


### Bug Fixes

* **block:** fix devnet Uzen timestamp override for shared Ethereum forks ([#153](https://github.com/taikoxyz/alethia-reth/issues/153)) ([bc92efc](https://github.com/taikoxyz/alethia-reth/commit/bc92efc10b1c79d3eedf878701a0fcc5bd22130f))
* **chainspec:** expose uzen blob params ([dedacae](https://github.com/taikoxyz/alethia-reth/commit/dedacaeeb3ed58661da37f135d150ad194c4a2e1))
* **chainspec:** expose Uzen blob params ([#152](https://github.com/taikoxyz/alethia-reth/issues/152)) ([dedacae](https://github.com/taikoxyz/alethia-reth/commit/dedacaeeb3ed58661da37f135d150ad194c4a2e1))
* **chainspec:** fix devnet genesis JSON ([#10](https://github.com/taikoxyz/alethia-reth/issues/10)) ([0216d7e](https://github.com/taikoxyz/alethia-reth/commit/0216d7e0ede67b1a57a141cf18b8cce863a97a9b))
* **chainspec:** regenerate genesis header on devnet Uzen override ([#154](https://github.com/taikoxyz/alethia-reth/issues/154)) ([426875d](https://github.com/taikoxyz/alethia-reth/commit/426875d6817c3c8b92bd1e87ea70b78eb2220310))
* decouple primitives from net feature ([69428d8](https://github.com/taikoxyz/alethia-reth/commit/69428d8dfab9281116920c169d05c74718e8c16b))
* **docker:** align Docker build/runtime base images ([#131](https://github.com/taikoxyz/alethia-reth/issues/131)) ([637f7a1](https://github.com/taikoxyz/alethia-reth/commit/637f7a150f72fe8d6cc5949a41aebb638a5305cf))
* **evm:** fix `reimburse_caller` implementation in EVM handler ([#17](https://github.com/taikoxyz/alethia-reth/issues/17)) ([238b4d9](https://github.com/taikoxyz/alethia-reth/commit/238b4d9cc4211c6eb0a926b99700d515df002c18))
* **evm:** fix a potential panic for `taiko_revm_spec` ([#54](https://github.com/taikoxyz/alethia-reth/issues/54)) ([5f4dba5](https://github.com/taikoxyz/alethia-reth/commit/5f4dba5fe67a555832f88fc03a2b4539df9fbfdc))
* **evm:** fix basefee sharing ([eba256a](https://github.com/taikoxyz/alethia-reth/commit/eba256a48a2e650c8170a5390622fe64ba8a5bc0))
* **evm:** touch `treasury_account` in `reward_beneficiary` ([2e51bce](https://github.com/taikoxyz/alethia-reth/commit/2e51bce7074e0d197500ad18555593b75b963be3))
* **factory:** fix `golden_touch_address_initialial_nonce` before execution ([33ddd2d](https://github.com/taikoxyz/alethia-reth/commit/33ddd2d359f2bedc8b46d7d45cb95f707ecd1ba0))
* fix `evm_env` ([e085cb6](https://github.com/taikoxyz/alethia-reth/commit/e085cb601cff99a71aba50b0cb7bbaf61a0ba39a))
* fix hex decoding ([9f7d804](https://github.com/taikoxyz/alethia-reth/commit/9f7d80464e2cde3d1bee9474e463ec8927455435))
* fix mainnet genesis JSON ([101fb28](https://github.com/taikoxyz/alethia-reth/commit/101fb284d0244455bd1979e6c9b0fdcc598f1d6a))
* fix RPC return types ([473cd19](https://github.com/taikoxyz/alethia-reth/commit/473cd199f6ea06459a2d64f936a56a4bbc9a32d5))
* **miner:** include extra data in payload id calculation ([e42d4b0](https://github.com/taikoxyz/alethia-reth/commit/e42d4b0fd91b6339c87ad0ac4da148a689b3c62f))
* **payload:** fix a self-recursion issue in `build` ([#70](https://github.com/taikoxyz/alethia-reth/issues/70)) ([09fc76a](https://github.com/taikoxyz/alethia-reth/commit/09fc76ab9343aebef43b3106a067d061d375e137))
* **payload:** include extra data in payload id calculation ([#87](https://github.com/taikoxyz/alethia-reth/issues/87)) ([e42d4b0](https://github.com/taikoxyz/alethia-reth/commit/e42d4b0fd91b6339c87ad0ac4da148a689b3c62f))
* rename fork to unzen ([2601082](https://github.com/taikoxyz/alethia-reth/commit/26010828d12e5b6a7f9cb7588278adef4268167c))
* **repo:** align Docker build/runtime base images and ignore worktrees ([637f7a1](https://github.com/taikoxyz/alethia-reth/commit/637f7a150f72fe8d6cc5949a41aebb638a5305cf))
* **repo:** decouple `primitives` from `net` feature ([#85](https://github.com/taikoxyz/alethia-reth/issues/85)) ([69428d8](https://github.com/taikoxyz/alethia-reth/commit/69428d8dfab9281116920c169d05c74718e8c16b))
* **repo:** fix a typo in `Cargo.toml` ([#15](https://github.com/taikoxyz/alethia-reth/issues/15)) ([b70eda7](https://github.com/taikoxyz/alethia-reth/commit/b70eda70de15d74e333d9c8d36641025138596c3))
* **repo:** fix workflows and release-please ([#39](https://github.com/taikoxyz/alethia-reth/issues/39)) ([4836da9](https://github.com/taikoxyz/alethia-reth/commit/4836da99d721a66b93772bba39e2b8ab65871222))
* **repo:** Update docker workflow ([263e4ca](https://github.com/taikoxyz/alethia-reth/commit/263e4ca8ed3567e8906841bb2ba9296a3ce2a219))
* **rpc,block:** avoid basefee unwrap; factor error mapping ([#105](https://github.com/taikoxyz/alethia-reth/issues/105)) ([0e2bde4](https://github.com/taikoxyz/alethia-reth/commit/0e2bde448433e23644d76a3b9a4fedcdefcd4e62))
* **rpc:** align taikoAuth batch lookup behavior with taiko-geth ([14b6eef](https://github.com/taikoxyz/alethia-reth/commit/14b6eeffcebe7be68d0603665872c32c3b0e2ffc))
* **rpc:** ensure withdrawals consistency in `eth_getBlockByNumber` response ([#90](https://github.com/taikoxyz/alethia-reth/issues/90)) ([dc179e6](https://github.com/taikoxyz/alethia-reth/commit/dc179e6138ebda069bf4d3f2d27dce60daf122ec))
* **rpc:** ensure withdrawals consistency in eth_getBlockByNumber response ([dc179e6](https://github.com/taikoxyz/alethia-reth/commit/dc179e6138ebda069bf4d3f2d27dce60daf122ec))
* **rpc:** fix state provider database in `tx_pool_content_with_min_tip` RPC ([d588a65](https://github.com/taikoxyz/alethia-reth/commit/d588a65c341cbf821f7c88beb08b262d5c129027))
* **rpc:** improve `set_head_l1_origin` return type ([152d020](https://github.com/taikoxyz/alethia-reth/commit/152d02086efefd4e3918fcc04ac98742a17cdd06))
* **rpc:** restore backward compatibility for `taikoAuth_txPoolContent` params (regression from eb30aeb) ([#119](https://github.com/taikoxyz/alethia-reth/issues/119)) ([5029777](https://github.com/taikoxyz/alethia-reth/commit/502977785555bd70d7282ee07a3621fa269f6fc3))
* use job-index for artifact names to avoid forward slash ([3b187f6](https://github.com/taikoxyz/alethia-reth/commit/3b187f6701660cfd7bb18381ccd5575d6dfbdf0b))
* use platform pair sanitization like taiko-mono ([8d46911](https://github.com/taikoxyz/alethia-reth/commit/8d46911d0d3d56d801c597b192efe0848dfef671))


### Chores

* **alethia-reth:** enforce docs/clippy standards and refactor taikoAuth tx-pool params ([eb30aeb](https://github.com/taikoxyz/alethia-reth/commit/eb30aeb0754270a3aa4e0b0bb8f42542bd082f3a))
* **bin:** update comments in `main.rs` ([689e68a](https://github.com/taikoxyz/alethia-reth/commit/689e68a5607fb798400f29c4e761f86c463f3eee))
* **block:** add `serde` feature ([#88](https://github.com/taikoxyz/alethia-reth/issues/88)) ([c1b15c4](https://github.com/taikoxyz/alethia-reth/commit/c1b15c4e3e10586c4025277f39868eb2a74ce92f))
* **block:** add some comments for `execute_block` ([#59](https://github.com/taikoxyz/alethia-reth/issues/59)) ([ad1028a](https://github.com/taikoxyz/alethia-reth/commit/ad1028aa5ab556878565345e8bdccbe0576b69d7))
* **block:** add Uzen parent beacon block root normalization ([#142](https://github.com/taikoxyz/alethia-reth/issues/142)) ([a61761e](https://github.com/taikoxyz/alethia-reth/commit/a61761ee9a8c172a222c6892325c6521a3abbfa5))
* **block:** remove an unnecessary method override for `ConfigureEvm` ([#69](https://github.com/taikoxyz/alethia-reth/issues/69)) ([588e077](https://github.com/taikoxyz/alethia-reth/commit/588e077400e7276304cd907eb0bc679b608b4b51))
* **block:** update Uzen requests hash reconstruction ([#144](https://github.com/taikoxyz/alethia-reth/issues/144)) ([c564833](https://github.com/taikoxyz/alethia-reth/commit/c564833c8af5330ec6e88df115fe156a80daeb7c))
* **chainspec:** remove `Hekla` and introduce `Tolba` network ([#35](https://github.com/taikoxyz/alethia-reth/issues/35)) ([2937d0a](https://github.com/taikoxyz/alethia-reth/commit/2937d0a0f68ab95848d26db928e8e107ec51d997))
* **chainspec:** rename `tolba` network to `taiko-hoodi` ([#43](https://github.com/taikoxyz/alethia-reth/issues/43)) ([3df171e](https://github.com/taikoxyz/alethia-reth/commit/3df171ea89777e45fb2ff7bcc24a31c3ee1ee26d))
* **chainspec:** set Masaya Unzen fork time to `2026-05-07 13:00 UTC` ([#169](https://github.com/taikoxyz/alethia-reth/issues/169)) ([d1e8318](https://github.com/taikoxyz/alethia-reth/commit/d1e831837fddfe6dbf8f7e43a77488316f1458bc))
* **chainspec:** update `TAIKO_HOODI_HARDFORKS` ([#107](https://github.com/taikoxyz/alethia-reth/issues/107)) ([a8f6232](https://github.com/taikoxyz/alethia-reth/commit/a8f62328350db14ef29b3f11cb5d94ae41cdf56a))
* **chainspec:** update devnet genesis and strip contractName ([#150](https://github.com/taikoxyz/alethia-reth/issues/150)) ([d85bc17](https://github.com/taikoxyz/alethia-reth/commit/d85bc17585a14c373fddf17e0cdd949b0eef884e))
* **chainspec:** update devnet genesis JSON ([#138](https://github.com/taikoxyz/alethia-reth/issues/138)) ([bd7c541](https://github.com/taikoxyz/alethia-reth/commit/bd7c541b68540d56f3240a3aef58af2386707e18))
* **chainspec:** update devnet genesis JSON ([#19](https://github.com/taikoxyz/alethia-reth/issues/19)) ([17b080b](https://github.com/taikoxyz/alethia-reth/commit/17b080bca7411ab1a853c2e5d4eb3a7bf3c3c2b2))
* **chainspec:** update devnet genesis JSON ([#45](https://github.com/taikoxyz/alethia-reth/issues/45)) ([fecf7f1](https://github.com/taikoxyz/alethia-reth/commit/fecf7f1c069d85e5fd1906252488d756bf4397a8))
* **chainspec:** update devnet genesis json ([#55](https://github.com/taikoxyz/alethia-reth/issues/55)) ([82b5f9a](https://github.com/taikoxyz/alethia-reth/commit/82b5f9a08fbe8917d269e3fe351e0d2f9e5012ee))
* **chainspec:** update devnet genesis JSON ([#9](https://github.com/taikoxyz/alethia-reth/issues/9)) ([41b965f](https://github.com/taikoxyz/alethia-reth/commit/41b965f120bcabadde6acd1eba538593e36b3c5e))
* **chainspec:** update Hoodi Shasta timestamp ([#108](https://github.com/taikoxyz/alethia-reth/issues/108)) ([55b1207](https://github.com/taikoxyz/alethia-reth/commit/55b1207ec4d2cd4d9918b6456d68f8014174cf24))
* **chainspec:** update Shasta devnet genesis JSON ([#26](https://github.com/taikoxyz/alethia-reth/issues/26)) ([14da7bd](https://github.com/taikoxyz/alethia-reth/commit/14da7bd2406bbba65e77ae2536273cf0b8b25ee7))
* **ci:** add `Dockerfile` ([4227b25](https://github.com/taikoxyz/alethia-reth/commit/4227b258bed79bbbb2c9b4022a4c921cd493b499))
* **ci:** build `linux/arm64` images in CI ([#44](https://github.com/taikoxyz/alethia-reth/issues/44)) ([e632c49](https://github.com/taikoxyz/alethia-reth/commit/e632c49d787fdf4f2aeae4aa96d51003d7f90db0))
* **ci:** create `rust.yml` ([484163f](https://github.com/taikoxyz/alethia-reth/commit/484163f1aec95e88d6e1bd39a1ab4af4c646dc91))
* **ci:** improve `docker-build` workflow ([#42](https://github.com/taikoxyz/alethia-reth/issues/42)) ([87c523b](https://github.com/taikoxyz/alethia-reth/commit/87c523b13402005b635261cf2375f4789a6e4092))
* **ci:** introduce `[profile.dev]` ([d2d0b70](https://github.com/taikoxyz/alethia-reth/commit/d2d0b70dd59f7422f1e286be46b2a91bc885ac03))
* **ci:** introduce `docker-build.yml` in workflow ([#14](https://github.com/taikoxyz/alethia-reth/issues/14)) ([05c013e](https://github.com/taikoxyz/alethia-reth/commit/05c013eed5cfb29cf0c0606af1b68c946a427cf7))
* **ci:** remove workflows before transition ([#5](https://github.com/taikoxyz/alethia-reth/issues/5)) ([b8dc379](https://github.com/taikoxyz/alethia-reth/commit/b8dc379fc4ebc73968df7fe71b9ef092e3c186fb))
* **ci:** revert `docker-build` action updates ([#45](https://github.com/taikoxyz/alethia-reth/issues/45)) ([ab588e8](https://github.com/taikoxyz/alethia-reth/commit/ab588e80a7738511f10696db09949ae703122bd6))
* **ci:** update `.release-please-manifest.json` ([#33](https://github.com/taikoxyz/alethia-reth/issues/33)) ([c145f3f](https://github.com/taikoxyz/alethia-reth/commit/c145f3f29dd978e2fa069aeefafbb10a87edbb02))
* **ci:** update `docker-build` workflow ([4bef5df](https://github.com/taikoxyz/alethia-reth/commit/4bef5dff5114c5d803c28728da7e852a68537442))
* **ci:** update `docker-build` workflow ([#22](https://github.com/taikoxyz/alethia-reth/issues/22)) ([d24d693](https://github.com/taikoxyz/alethia-reth/commit/d24d693b7a58312d6ab28fd9daaac45fdb8bff2f))
* **ci:** update `release-please` manifest ([#32](https://github.com/taikoxyz/alethia-reth/issues/32)) ([bb1c36f](https://github.com/taikoxyz/alethia-reth/commit/bb1c36f679cb9f161bed9b9c17a98a2f4780cad7))
* **ci:** update `release-please` workflow ([#28](https://github.com/taikoxyz/alethia-reth/issues/28)) ([7f615cc](https://github.com/taikoxyz/alethia-reth/commit/7f615cc03898ae0ccd78cd49b2f204a900eb71d4))
* **ci:** update `release-please` workflow ([#30](https://github.com/taikoxyz/alethia-reth/issues/30)) ([9a80fe2](https://github.com/taikoxyz/alethia-reth/commit/9a80fe247334a4ee2a4498abfe9de1befa54989e))
* **consensus,evm:** harden helers and payload accounting ([3efd144](https://github.com/taikoxyz/alethia-reth/commit/3efd1442f82c2430471b0cd1e6a48a32e6196166))
* **consensus,evm:** harden helpers and payload accounting ([#71](https://github.com/taikoxyz/alethia-reth/issues/71)) ([3efd144](https://github.com/taikoxyz/alethia-reth/commit/3efd1442f82c2430471b0cd1e6a48a32e6196166))
* **consensus:** rename `ANCHOR_V3_GAS_LIMIT` to `ANCHOR_V3_V4_GAS_LIMIT` ([#65](https://github.com/taikoxyz/alethia-reth/issues/65)) ([9d9899d](https://github.com/taikoxyz/alethia-reth/commit/9d9899db9abe0d3bcfaf475d6afc75716df2c741))
* **consensus:** rename fork to Unzen ([#168](https://github.com/taikoxyz/alethia-reth/issues/168)) ([2601082](https://github.com/taikoxyz/alethia-reth/commit/26010828d12e5b6a7f9cb7588278adef4268167c))
* **consensus:** update checks ([480ecb6](https://github.com/taikoxyz/alethia-reth/commit/480ecb6657f9998627d4ecbef0da452c33b34515))
* **consensus:** update pre-execution block validation ([#140](https://github.com/taikoxyz/alethia-reth/issues/140)) ([1fcc10c](https://github.com/taikoxyz/alethia-reth/commit/1fcc10c48f31fe781c0459d31d2f585f48a9313c))
* **db:** add more comments for `StoredL1Origin` ([fdb2ce9](https://github.com/taikoxyz/alethia-reth/commit/fdb2ce9388a5bc839c0d6197ee9b597606149168))
* **deps:** bump `reth` to `v2.1.0` ([#158](https://github.com/taikoxyz/alethia-reth/issues/158)) ([aba0499](https://github.com/taikoxyz/alethia-reth/commit/aba0499ca74ac2a3e40cff34ca8d55bdef9916c1))
* **deps:** bump reth to v1.11.1 ([be4afca](https://github.com/taikoxyz/alethia-reth/commit/be4afca64b2f668571bfeae3a9fffc35f016fbcb))
* **deps:** bump reth to v1.11.3 and align Rust toolchains ([9705d85](https://github.com/taikoxyz/alethia-reth/commit/9705d857c8ae365e6abb6273b843aab88d98ef87))
* **deps:** upgrade reth to v1.11.0 and align related dependencies ([15edc4b](https://github.com/taikoxyz/alethia-reth/commit/15edc4b6c13bc7a9cbf0e026fa329bf30f535139))
* **docker:** use `nightly` as default tag ([#18](https://github.com/taikoxyz/alethia-reth/issues/18)) ([d80dc0b](https://github.com/taikoxyz/alethia-reth/commit/d80dc0b11b4f5d82c54cfc9eaf68360d44c046d0))
* **evm:** update comments in `evm` pkg ([110f248](https://github.com/taikoxyz/alethia-reth/commit/110f248bc8e8bcc57df86d7b83677d39ef8cd913))
* **factory:** remove unused code ([4fd90f7](https://github.com/taikoxyz/alethia-reth/commit/4fd90f7edba425d555fb56f98820aa7cbcb40596))
* **factory:** update comments in `factory` pkg ([f78de75](https://github.com/taikoxyz/alethia-reth/commit/f78de75f443568dc510692f68e2a60e03363a6f0))
* **main:** release 0.1.0 ([#31](https://github.com/taikoxyz/alethia-reth/issues/31)) ([9d08ff3](https://github.com/taikoxyz/alethia-reth/commit/9d08ff34254626d47d927c0e9402ca3979e0f66a))
* **main:** release 0.2.0 ([#43](https://github.com/taikoxyz/alethia-reth/issues/43)) ([e220b80](https://github.com/taikoxyz/alethia-reth/commit/e220b806d8a2ed003f1e652af813847d3ea8f50c))
* **main:** release 0.3.0 ([#2](https://github.com/taikoxyz/alethia-reth/issues/2)) ([582a004](https://github.com/taikoxyz/alethia-reth/commit/582a004a29eb5b420ede49e5323f6eeafc9a9df2))
* **main:** release 0.4.0 ([#4](https://github.com/taikoxyz/alethia-reth/issues/4)) ([42894de](https://github.com/taikoxyz/alethia-reth/commit/42894ded960af2d29ada1a259d857294755ab904))
* **main:** release 0.5.0 ([#40](https://github.com/taikoxyz/alethia-reth/issues/40)) ([3bcdad1](https://github.com/taikoxyz/alethia-reth/commit/3bcdad118072d0c5e50950449dbbc54187332b29))
* **main:** release 0.6.0 ([#47](https://github.com/taikoxyz/alethia-reth/issues/47)) ([80943c0](https://github.com/taikoxyz/alethia-reth/commit/80943c07c3fe8d3e2102f8132ba778ae54f6ac86))
* **main:** release 0.7.0 ([#66](https://github.com/taikoxyz/alethia-reth/issues/66)) ([f38396e](https://github.com/taikoxyz/alethia-reth/commit/f38396ed23493cfb9e7c6e8cf08904fd0cc4858a))
* **main:** release 0.7.1 ([#139](https://github.com/taikoxyz/alethia-reth/issues/139)) ([2415860](https://github.com/taikoxyz/alethia-reth/commit/2415860654d031d6ef70767b59c0d931a3beff44))
* **payload:** change payload version to `PAYLOAD_ID_VERSION_V2` ([#163](https://github.com/taikoxyz/alethia-reth/issues/163)) ([122f19b](https://github.com/taikoxyz/alethia-reth/commit/122f19b3fe5be6b90397cc580bda4e7f06b2f1fd))
* **payload:** improve payload builder ([360e32f](https://github.com/taikoxyz/alethia-reth/commit/360e32f2a2fa04ace7cc4ff47eac3d0bc7123025))
* remove an unused mod ([a4312bb](https://github.com/taikoxyz/alethia-reth/commit/a4312bba1317c05303d9b9502e77cbbb5b37c18f))
* **repo:** add multi-arch build separately on architecture-specific runners ([61292b8](https://github.com/taikoxyz/alethia-reth/commit/61292b8205de7297317722b98ab2d471e240acf1))
* **repo:** align `reth` dependencies to `v1.10.1` ([#97](https://github.com/taikoxyz/alethia-reth/issues/97)) ([20f8584](https://github.com/taikoxyz/alethia-reth/commit/20f8584a682ff12db183179299a935ac19a939aa))
* **repo:** always use `alethia-reth` as package name ([#28](https://github.com/taikoxyz/alethia-reth/issues/28)) ([94ac428](https://github.com/taikoxyz/alethia-reth/commit/94ac4281752e68b8f135c23a083b7c4d05ffa6ca))
* **repo:** bump `reth` dependency to `v1.6.0` ([#16](https://github.com/taikoxyz/alethia-reth/issues/16)) ([6852971](https://github.com/taikoxyz/alethia-reth/commit/6852971cd530ec47ee0944b7c7d84cb6948cbb1f))
* **repo:** bump `reth` to `v1.10.2` ([#102](https://github.com/taikoxyz/alethia-reth/issues/102)) ([a89ade3](https://github.com/taikoxyz/alethia-reth/commit/a89ade33e6561f121f644f7cb91cb73c6e5063e4))
* **repo:** bump `reth` to `v1.11.1` ([#121](https://github.com/taikoxyz/alethia-reth/issues/121)) ([be4afca](https://github.com/taikoxyz/alethia-reth/commit/be4afca64b2f668571bfeae3a9fffc35f016fbcb))
* **repo:** bump `reth` to `v1.11.2` ([#128](https://github.com/taikoxyz/alethia-reth/issues/128)) ([6909c3a](https://github.com/taikoxyz/alethia-reth/commit/6909c3ae3b8a1a1937190cee0f5e56ce9cb5b560))
* **repo:** bump reth dependency to `v2.0.0` ([#137](https://github.com/taikoxyz/alethia-reth/issues/137)) ([b7f8ef4](https://github.com/taikoxyz/alethia-reth/commit/b7f8ef4d764b002623ec7e65af14c0c319c76216))
* **repo:** bump reth to `v1.11.3` and align Rust toolchains ([#130](https://github.com/taikoxyz/alethia-reth/issues/130)) ([9705d85](https://github.com/taikoxyz/alethia-reth/commit/9705d857c8ae365e6abb6273b843aab88d98ef87))
* **repo:** enforce docs/clippy standards and update `AGENTS.md` ([#118](https://github.com/taikoxyz/alethia-reth/issues/118)) ([eb30aeb](https://github.com/taikoxyz/alethia-reth/commit/eb30aeb0754270a3aa4e0b0bb8f42542bd082f3a))
* **repo:** improve logging messages ([a7ef5c9](https://github.com/taikoxyz/alethia-reth/commit/a7ef5c9b4da09eb6c98e48ec3fd930ec9c99a94c))
* **repo:** introduce `AGENTS.md` ([#34](https://github.com/taikoxyz/alethia-reth/issues/34)) ([7dbd4fc](https://github.com/taikoxyz/alethia-reth/commit/7dbd4fc03e2fef913e98cafa37f77a5eca552ef2))
* **repo:** introduce `clippy` rules ([#23](https://github.com/taikoxyz/alethia-reth/issues/23)) ([ec0080e](https://github.com/taikoxyz/alethia-reth/commit/ec0080e59ca5f3dd0091646d325ca127373bae48))
* **repo:** introduce `justfile` ([#33](https://github.com/taikoxyz/alethia-reth/issues/33)) ([6c8fd92](https://github.com/taikoxyz/alethia-reth/commit/6c8fd92a1d5871bec915e3e0b3de82aeaa8e5244))
* **repo:** introduce `release-please` ([#26](https://github.com/taikoxyz/alethia-reth/issues/26)) ([05db995](https://github.com/taikoxyz/alethia-reth/commit/05db99557cce56ed2c860202aa1666f9c76262d3))
* **repo:** introduce `rustfmt.toml` ([#22](https://github.com/taikoxyz/alethia-reth/issues/22)) ([a3b9272](https://github.com/taikoxyz/alethia-reth/commit/a3b9272d1b8b7e81132fc814b7c6f60d57b6b0cf))
* **repo:** introduce `typos.yaml` ([#24](https://github.com/taikoxyz/alethia-reth/issues/24)) ([ccf5d88](https://github.com/taikoxyz/alethia-reth/commit/ccf5d883c8dd38bb4c708c39b3465ad86a3ebb86))
* **repo:** migrate Docker builds to Google Artifact Registry ([#13](https://github.com/taikoxyz/alethia-reth/issues/13)) ([fa79b9e](https://github.com/taikoxyz/alethia-reth/commit/fa79b9e15d2aa763dfb075dfbbc4c23ec0040f5b))
* **repo:** migrate workflows ([#18](https://github.com/taikoxyz/alethia-reth/issues/18)) ([6c7ccba](https://github.com/taikoxyz/alethia-reth/commit/6c7ccba6205ae5d3689b253bacd0a37e2eb1f6c2))
* **repo:** release please token update ([#17](https://github.com/taikoxyz/alethia-reth/issues/17)) ([e7f12ce](https://github.com/taikoxyz/alethia-reth/commit/e7f12ce3c36a59ca02ee5660d085e380c980e4d3))
* **repo:** remove some unnecessary bounds ([721a2e7](https://github.com/taikoxyz/alethia-reth/commit/721a2e731b4e2880bb0291358a5289df87ed5387))
* **repo:** update `Cargo.lock` ([#41](https://github.com/taikoxyz/alethia-reth/issues/41)) ([8cf2220](https://github.com/taikoxyz/alethia-reth/commit/8cf2220c22510f60aa88f580d8703100c3d0eba9))
* **repo:** update `reth` dependencies to `v1.5.1` ([#9](https://github.com/taikoxyz/alethia-reth/issues/9)) ([c155d15](https://github.com/taikoxyz/alethia-reth/commit/c155d158e7902cb78986cc142fb5bf00987b56a6))
* **repo:** update builds to run separately on architecture-specific runners ([3b10dfa](https://github.com/taikoxyz/alethia-reth/commit/3b10dfaa5e068fc7393e3a4ab257d047d0321d9a))
* **repo:** update project type in `release-please-config.json` ([#29](https://github.com/taikoxyz/alethia-reth/issues/29)) ([699930f](https://github.com/taikoxyz/alethia-reth/commit/699930f0ae2f7e5f9fa73ae94ea9d025326c9f62))
* **repo:** updates based on Claude Code report ([#41](https://github.com/taikoxyz/alethia-reth/issues/41)) ([b9485c1](https://github.com/taikoxyz/alethia-reth/commit/b9485c1fb80582b2b9f3125dea5a03df16832a63))
* **repo:** upgrade `reth` to `v1.11.0` and align related dependencies ([#116](https://github.com/taikoxyz/alethia-reth/issues/116)) ([15edc4b](https://github.com/taikoxyz/alethia-reth/commit/15edc4b6c13bc7a9cbf0e026fa329bf30f535139))
* **rpc:** fix lint warnings ([393a85c](https://github.com/taikoxyz/alethia-reth/commit/393a85c8c61ef0bc7e9b75b94990a5a4c57b2f56))
* **rpc:** improve comments in `rpc` pkg ([67564cf](https://github.com/taikoxyz/alethia-reth/commit/67564cf74cbc442b1b1f7882db0c0eb3439d643a))
* **rpc:** improve provider error handling ([545d707](https://github.com/taikoxyz/alethia-reth/commit/545d707b109474aa37c96ca577b3d76df3026749))
* **rpc:** normalize Uzen parent beacon block root in engine validator ([#143](https://github.com/taikoxyz/alethia-reth/issues/143)) ([b3f4ee9](https://github.com/taikoxyz/alethia-reth/commit/b3f4ee9f56d9ee9638b1de4b688bd57907ea7818))
* **rust:** update `Cargo.toml` ([c22a490](https://github.com/taikoxyz/alethia-reth/commit/c22a490b3afaedb3f32e07af3ca90d57e0834842))
* update genesis json ([17481e8](https://github.com/taikoxyz/alethia-reth/commit/17481e83135b4022356d84f8b3ac0c74e874ca65))


### Documentation

* **db:** update comments in `db` pkg ([0ddc4d3](https://github.com/taikoxyz/alethia-reth/commit/0ddc4d31eb5fce7115df2651c9e93f8a5669c532))
* **README:** add CI badge in `README` ([#25](https://github.com/taikoxyz/alethia-reth/issues/25)) ([d246f27](https://github.com/taikoxyz/alethia-reth/commit/d246f2736f6a64ce8b7b6c845fada0a2ade84fbe))
* **repo:** create a Claude code audit report ([#40](https://github.com/taikoxyz/alethia-reth/issues/40)) ([4847949](https://github.com/taikoxyz/alethia-reth/commit/484794989daca04192dc7d9149adaee25b61eb77))
* **repo:** improve building docs ([517a04c](https://github.com/taikoxyz/alethia-reth/commit/517a04c24b1abee1629da7e199df0e66b34ed935))
* **repo:** update `README.md` ([#50](https://github.com/taikoxyz/alethia-reth/issues/50)) ([a5119bd](https://github.com/taikoxyz/alethia-reth/commit/a5119bdd4dc24edcf64faa90b4af61aa2f33345b))
* **repo:** update `README` ([f763f94](https://github.com/taikoxyz/alethia-reth/commit/f763f94f40875ea32efa6c8086aedf6e0cde0dbe))
* **repo:** update `README` ([c0a31b8](https://github.com/taikoxyz/alethia-reth/commit/c0a31b840fca20d70a01a87594083e7c8bee791c))
* **repo:** update `README` for using `just test` ([#36](https://github.com/taikoxyz/alethia-reth/issues/36)) ([fe211c2](https://github.com/taikoxyz/alethia-reth/commit/fe211c2bd6a7ba7fac9fce7500946488ec89091b))
* **repo:** update README ([573aa97](https://github.com/taikoxyz/alethia-reth/commit/573aa9771dd2af48f06c5e1f952d14b78faef12c))
* **repo:** update README.md ([ca3fea2](https://github.com/taikoxyz/alethia-reth/commit/ca3fea209c9eabaac476c2faf1e2ec0a7deca620))
* **repo:** update some docs after repository transfer ([#1](https://github.com/taikoxyz/alethia-reth/issues/1)) ([5abaa0e](https://github.com/taikoxyz/alethia-reth/commit/5abaa0e618c837eacaa7d07e3334056c6cac2d5f))
* **repo:** update URLs in `README` ([#13](https://github.com/taikoxyz/alethia-reth/issues/13)) ([bb06ddc](https://github.com/taikoxyz/alethia-reth/commit/bb06ddc3744bbf48f6c20d5ce14bd1979054874a))
* **rpc:** add more comments in `tx_pool_content_with_min_tip` ([5ed6b33](https://github.com/taikoxyz/alethia-reth/commit/5ed6b33bb2b1421f3ad6d198bb14b447449c4533))


### Code Refactoring

* **block:** extract shared transaction selection logic into `tx_selection` module ([#94](https://github.com/taikoxyz/alethia-reth/issues/94)) ([03e4879](https://github.com/taikoxyz/alethia-reth/commit/03e4879989c412cc5c542c7017dc26b25bfd3455))
* **block:** refactor `block` package ([91e00d2](https://github.com/taikoxyz/alethia-reth/commit/91e00d2143e631a45f32c134bf68e5f04a94af1f))
* **cli:** use `wait_for_node_exit()` in alethia-reth main ([3edd4d0](https://github.com/taikoxyz/alethia-reth/commit/3edd4d08b5b05e261939ed63f980e0a6a4d05666))
* **evm:** move the execution traits to `execution.rs` ([dd1f754](https://github.com/taikoxyz/alethia-reth/commit/dd1f75421f12bd69cd92e5f435436125bd10edc5))
* **main:** use `wait_for_node_exit()` ([#117](https://github.com/taikoxyz/alethia-reth/issues/117)) ([3edd4d0](https://github.com/taikoxyz/alethia-reth/commit/3edd4d08b5b05e261939ed63f980e0a6a4d05666))
* **node-builder:** simplify builder structs and remove unnecessary attributes ([#84](https://github.com/taikoxyz/alethia-reth/issues/84)) ([8b1d020](https://github.com/taikoxyz/alethia-reth/commit/8b1d020f66e5394764cb1ebcc70e2e864b6d973c))
* **repo:** extract `rpc-types` crate, `primitives::taiko` module, and `anchor_constants` behind feature gate ([#129](https://github.com/taikoxyz/alethia-reth/issues/129)) ([03fc092](https://github.com/taikoxyz/alethia-reth/commit/03fc0929b324aff68ee5bc26f1c0a8169b58060b))
* **repo:** improve agent-native readiness with Rust checks and add baseline tests ([#123](https://github.com/taikoxyz/alethia-reth/issues/123)) ([418fe54](https://github.com/taikoxyz/alethia-reth/commit/418fe5400167420cb245f2bf5c26273b4b8e7e86))
* **repo:** introduce minimum scope of dependencies for zkvm usage ([#79](https://github.com/taikoxyz/alethia-reth/issues/79)) ([a3cccc0](https://github.com/taikoxyz/alethia-reth/commit/a3cccc0dd6cb76a0b82f929d82db1a7199c247eb))
* **repo:** modularize core modules and harden CI/agent workflows ([ead6ae0](https://github.com/taikoxyz/alethia-reth/commit/ead6ae0b71fd1186a838e42c36b7e9cc81582e19))
* **repo:** refine workspace layout by modularizing crates ([#37](https://github.com/taikoxyz/alethia-reth/issues/37)) ([a9f7cfe](https://github.com/taikoxyz/alethia-reth/commit/a9f7cfee9fc6d950eee54628786c808bcf313cf6))
* **repo:** rename the `alethia-reth` crate to `alethia-reth-node` ([#38](https://github.com/taikoxyz/alethia-reth/issues/38)) ([8fce9a5](https://github.com/taikoxyz/alethia-reth/commit/8fce9a5d3b8f0b8b422de9d8c5889fbb067a759d))
* **repo:** simplify some implementation ([#83](https://github.com/taikoxyz/alethia-reth/issues/83)) ([8871786](https://github.com/taikoxyz/alethia-reth/commit/887178653bc0a277a19c05c5b4a4270b5a10109f))
* **repo:** split `auth`/`validation`/`tx-selection`/`builder` into focused modules ([#124](https://github.com/taikoxyz/alethia-reth/issues/124)) ([ead6ae0](https://github.com/taikoxyz/alethia-reth/commit/ead6ae0b71fd1186a838e42c36b7e9cc81582e19))
* **reth:** clean up tx selection and auth rpc tests ([#125](https://github.com/taikoxyz/alethia-reth/issues/125)) ([a575e62](https://github.com/taikoxyz/alethia-reth/commit/a575e625374de3403df8517069626d007102cfc8))
* **rpc:** consolidate L1 origin conversion into single helper ([#159](https://github.com/taikoxyz/alethia-reth/issues/159)) ([08af1a0](https://github.com/taikoxyz/alethia-reth/commit/08af1a077cfb98f8e6df95fec2f130901c8698b1))
* **rpc:** introduce `rpc/engine` package ([6835504](https://github.com/taikoxyz/alethia-reth/commit/6835504540becfc25b3aa974addd0335111f7225))
* **rpc:** replace TaikoEthApi newtype with type alias ([#82](https://github.com/taikoxyz/alethia-reth/issues/82)) ([a011964](https://github.com/taikoxyz/alethia-reth/commit/a0119642a88c47acac42471c2585bbb9b42a9110))
* **rpc:** use payload builder resolve path for `wait_for_built_payload` ([#72](https://github.com/taikoxyz/alethia-reth/issues/72)) ([bc8a18f](https://github.com/taikoxyz/alethia-reth/commit/bc8a18f97eb14542fa14bea4c8c3501d911419a8))
* simplify builder structs and remove unnecessary attributes ([8b1d020](https://github.com/taikoxyz/alethia-reth/commit/8b1d020f66e5394764cb1ebcc70e2e864b6d973c))


### Performance Improvements

* **repo:** reduce allocations and remove base-fee unwraps across `consensus`/`block`/`primitives` ([#106](https://github.com/taikoxyz/alethia-reth/issues/106)) ([c7fc51d](https://github.com/taikoxyz/alethia-reth/commit/c7fc51d67b289cf2895fb0214d23583ccc1cccbe))
* **rpc,payload,block,db:** reduce cloning and preallocate lists ([#104](https://github.com/taikoxyz/alethia-reth/issues/104)) ([f765312](https://github.com/taikoxyz/alethia-reth/commit/f765312a8ad05a9b609630fd7f25f36710b50fc7))
* **rpc:** align batch last-block scan optimization and head uncertainty logic  ([#109](https://github.com/taikoxyz/alethia-reth/issues/109)) ([d5a6b6a](https://github.com/taikoxyz/alethia-reth/commit/d5a6b6aca5b38ddcab4f134285b13c23095869d1))


### Tests

* add debug info ([145c6ad](https://github.com/taikoxyz/alethia-reth/commit/145c6ad30304172f1aea6691e622af3fd28d1e26))
* add genesis hash test ([cd28bef](https://github.com/taikoxyz/alethia-reth/commit/cd28befb2d7b55573826ed96c37c02d2236d9be2))
* **block:** add more tests for `TaikoBlockExecutorFactory` ([#49](https://github.com/taikoxyz/alethia-reth/issues/49)) ([f7d66f0](https://github.com/taikoxyz/alethia-reth/commit/f7d66f0838bd20e18b77968bcf7310bec534f46b))
* **block:** add more unit tests ([068a027](https://github.com/taikoxyz/alethia-reth/commit/068a02766e8964fa40a6b2eab5f2d711e659731a))
* **chainspec:** add more unit tests ([1ad7b7a](https://github.com/taikoxyz/alethia-reth/commit/1ad7b7a00d0336f3b95741aac2b27e7cf1357054))
* **chainspec:** fix parser tests ([6ea1a46](https://github.com/taikoxyz/alethia-reth/commit/6ea1a4656a6829fe02c0cfd45ed779162eab662e))
* **cli:** add tests for `TaikoTables` ([763f6cd](https://github.com/taikoxyz/alethia-reth/commit/763f6cd7943459e29af92db39429bfe659a5a7fe))
* **consensus:** add more block validation unit tests ([3e445cd](https://github.com/taikoxyz/alethia-reth/commit/3e445cdde490cc7e783a00961094145166185588))
* **consensus:** fix test errors ([c6835ec](https://github.com/taikoxyz/alethia-reth/commit/c6835ec0b2088f08093f981d03e9bb8f896e36e3))
* **db:** add more tests for `StoredL1Origin` compression ([5e24160](https://github.com/taikoxyz/alethia-reth/commit/5e241608a31207a50479ceae1daa40fbac9a9e0d))
* **evm:** add more evm unit tests ([d2baede](https://github.com/taikoxyz/alethia-reth/commit/d2baedec7169b6d1afd66ebdb396eb674e5808e0))
* **evm:** fix an unit test ([#37](https://github.com/taikoxyz/alethia-reth/issues/37)) ([fda652a](https://github.com/taikoxyz/alethia-reth/commit/fda652a0eacb0578d0719fe6dabb97bc66886c38))
* **rpc:** update more tests ([bb2e735](https://github.com/taikoxyz/alethia-reth/commit/bb2e7353f228b56a67a6d273ca7a24358d2aa417))


### Workflow

* **repo:** add claude workflows ([#27](https://github.com/taikoxyz/alethia-reth/issues/27)) ([01cdc56](https://github.com/taikoxyz/alethia-reth/commit/01cdc563552290785073fdbdd1e4f10c416d0941))
* **repo:** add timeout to docker build ([68ae907](https://github.com/taikoxyz/alethia-reth/commit/68ae907fe83bdc405d94d1a51e5ebdef44f60ae6))
* **repo:** add timeout to docker build ([114976d](https://github.com/taikoxyz/alethia-reth/commit/114976d66d32bc13b8eb5775b28174244e119bf1))
* **repo:** enable `Claude Code` in workflow ([#39](https://github.com/taikoxyz/alethia-reth/issues/39)) ([d612ae5](https://github.com/taikoxyz/alethia-reth/commit/d612ae5febd3484740f1a8cbf714b71af8d2f770))
* **repo:** more improvements ([fa42db7](https://github.com/taikoxyz/alethia-reth/commit/fa42db7e3f4a449c3849abf5d5b9c7653fa22bf7))

## [0.7.1](https://github.com/taikoxyz/alethia-reth/compare/v0.7.0...v0.7.1) (2026-04-09)


### Chores

* **chainspec:** update devnet genesis JSON ([#138](https://github.com/taikoxyz/alethia-reth/issues/138)) ([bd7c541](https://github.com/taikoxyz/alethia-reth/commit/bd7c541b68540d56f3240a3aef58af2386707e18))
* **consensus:** update pre-execution block validation ([#140](https://github.com/taikoxyz/alethia-reth/issues/140)) ([1fcc10c](https://github.com/taikoxyz/alethia-reth/commit/1fcc10c48f31fe781c0459d31d2f585f48a9313c))
* **repo:** bump reth dependency to `v2.0.0` ([#137](https://github.com/taikoxyz/alethia-reth/issues/137)) ([b7f8ef4](https://github.com/taikoxyz/alethia-reth/commit/b7f8ef4d764b002623ec7e65af14c0c319c76216))

## [0.7.0](https://github.com/taikoxyz/alethia-reth/compare/v0.6.0...v0.7.0) (2026-03-31)


### Features

* **block:** add zlib guard for DA size limit ([#98](https://github.com/taikoxyz/alethia-reth/issues/98)) ([008f71a](https://github.com/taikoxyz/alethia-reth/commit/008f71acbdf7e16cc9c001f106e1210c64605e82))
* **chainspec:** add Taiko Masaya network support ([#112](https://github.com/taikoxyz/alethia-reth/issues/112)) ([e94302c](https://github.com/taikoxyz/alethia-reth/commit/e94302ce89f73c845f27194b20f2e9faedf7b9c6))
* **chainspec:** changes for moving bond to L1 ([#81](https://github.com/taikoxyz/alethia-reth/issues/81)) ([1690b37](https://github.com/taikoxyz/alethia-reth/commit/1690b37a79c545d1f39deeb6f8fee5d1750c8415))
* **chainspec:** update devnet genesis JSON ([#74](https://github.com/taikoxyz/alethia-reth/issues/74)) ([6fa1e25](https://github.com/taikoxyz/alethia-reth/commit/6fa1e25c5f55016f6d73213147ffa337d54b7749))
* **chainspec:** update devnet genesis JSON ([#75](https://github.com/taikoxyz/alethia-reth/issues/75)) ([ad01127](https://github.com/taikoxyz/alethia-reth/commit/ad011273c05d05fd034f2957cd5c6f46003f6d07))
* **chainspec:** update devnet genesis JSON ([#76](https://github.com/taikoxyz/alethia-reth/issues/76)) ([3366970](https://github.com/taikoxyz/alethia-reth/commit/336697077754eef59f9916b9e7843301686c483f))
* **chainspec:** update devnet genesis JSON ([#77](https://github.com/taikoxyz/alethia-reth/issues/77)) ([f87699f](https://github.com/taikoxyz/alethia-reth/commit/f87699fc736caeb59d87be1e3170fecf15a3cc6f))
* **chainspec:** update mainnet Shasta timestamp ([#127](https://github.com/taikoxyz/alethia-reth/issues/127)) ([6615755](https://github.com/taikoxyz/alethia-reth/commit/6615755c1c2e62e32b5c0428863ec950783f101e))
* **consensus:** add Shasta EOP flag and remove batch-to-last-block DB mapping ([#99](https://github.com/taikoxyz/alethia-reth/issues/99)) ([cf52f4c](https://github.com/taikoxyz/alethia-reth/commit/cf52f4cdf253a29cc357b6ae1f57b6702ef9736c))
* **consensus:** parameterize EIP-4396 min base fee clamp and set Mainnet floor to `0.01` Gwei ([#113](https://github.com/taikoxyz/alethia-reth/issues/113)) ([e0dec6f](https://github.com/taikoxyz/alethia-reth/commit/e0dec6fe87490d2b0ca6d5bd8858e12c2a17b29a))
* **consensus:** update `anchorV4` selector for sequential proving design && update devnet genesis json ([#73](https://github.com/taikoxyz/alethia-reth/issues/73)) ([e07c13f](https://github.com/taikoxyz/alethia-reth/commit/e07c13fc011798adfa5436f24646b7305337cdf3))
* **payload:** add blob size limit check in new mode block building ([#93](https://github.com/taikoxyz/alethia-reth/issues/93)) ([3e0fdad](https://github.com/taikoxyz/alethia-reth/commit/3e0fdad9b9fbf7f6550c7209185fd6623468452c))
* **payload:** align Engine API block build flow and drop redundant txlist prebuild ([#89](https://github.com/taikoxyz/alethia-reth/issues/89)) ([a3732d3](https://github.com/taikoxyz/alethia-reth/commit/a3732d3ca6a473ce96274e58d26bdef75ad2befe))
* **payload:** make `payload_id_taiko` public ([#92](https://github.com/taikoxyz/alethia-reth/issues/92)) ([5137cd8](https://github.com/taikoxyz/alethia-reth/commit/5137cd8aa1a5c1602bd61b0851211dfdf5913c3b))
* rename some crates ([a3cccc0](https://github.com/taikoxyz/alethia-reth/commit/a3cccc0dd6cb76a0b82f929d82db1a7199c247eb))
* **repo:** bump `reth` dependency to `v1.10.0` ([#91](https://github.com/taikoxyz/alethia-reth/issues/91)) ([2d6587c](https://github.com/taikoxyz/alethia-reth/commit/2d6587c91c7857144a047b5cf9b011510609b2c8))
* **rpc:** align `RpcL1Origin` signature serde ([#132](https://github.com/taikoxyz/alethia-reth/issues/132)) ([fe78eb3](https://github.com/taikoxyz/alethia-reth/commit/fe78eb3bda2f73f4713ee7868024ade9b6f2a717))
* **rpc:** align `taikoAuth` batch lookup behavior with `taiko-geth` ([#114](https://github.com/taikoxyz/alethia-reth/issues/114)) ([14b6eef](https://github.com/taikoxyz/alethia-reth/commit/14b6eeffcebe7be68d0603665872c32c3b0e2ffc))
* **rpc:** cap batch lookback and return explicit lookback-exceeded error ([#101](https://github.com/taikoxyz/alethia-reth/issues/101)) ([e507512](https://github.com/taikoxyz/alethia-reth/commit/e5075126189949ba6ae6a8082f08aaa0352c7f52))
* **rpc:** derive proposal scan head from head L1 origin ([#100](https://github.com/taikoxyz/alethia-reth/issues/100)) ([3f2d51d](https://github.com/taikoxyz/alethia-reth/commit/3f2d51d28e57f69d97ea5a2cc090b23fbeb8ce19))
* **rpc:** introduce auth api `taikoAuth_lastCertainBlockIDByBatchID` ([#135](https://github.com/taikoxyz/alethia-reth/issues/135)) ([d25fa88](https://github.com/taikoxyz/alethia-reth/commit/d25fa8823b766f0f66c0ee272a0460cfa0e3afec))
* **rpc:** make `signature_hex_serde` public ([#133](https://github.com/taikoxyz/alethia-reth/issues/133)) ([432362e](https://github.com/taikoxyz/alethia-reth/commit/432362e14ee69d6b1affb5ba3108cd62e2b2e7dd))
* **rpc:** move batch lookup RPCs to `taikoAuth` and align with `taiko-geth` ([#103](https://github.com/taikoxyz/alethia-reth/issues/103)) ([41fac9f](https://github.com/taikoxyz/alethia-reth/commit/41fac9fd014a9944439aa2c2fbae56f9f1a627f3))
* **taiko:** introduce auth api `taikoAuth_lastCertainL1OriginByBatchID` ([#136](https://github.com/taikoxyz/alethia-reth/issues/136)) ([1a60419](https://github.com/taikoxyz/alethia-reth/commit/1a60419a419d3cb38a8e68581391b2615f0fa0c3))


### Bug Fixes

* decouple primitives from net feature ([69428d8](https://github.com/taikoxyz/alethia-reth/commit/69428d8dfab9281116920c169d05c74718e8c16b))
* **docker:** align Docker build/runtime base images ([#131](https://github.com/taikoxyz/alethia-reth/issues/131)) ([637f7a1](https://github.com/taikoxyz/alethia-reth/commit/637f7a150f72fe8d6cc5949a41aebb638a5305cf))
* **miner:** include extra data in payload id calculation ([e42d4b0](https://github.com/taikoxyz/alethia-reth/commit/e42d4b0fd91b6339c87ad0ac4da148a689b3c62f))
* **payload:** fix a self-recursion issue in `build` ([#70](https://github.com/taikoxyz/alethia-reth/issues/70)) ([09fc76a](https://github.com/taikoxyz/alethia-reth/commit/09fc76ab9343aebef43b3106a067d061d375e137))
* **payload:** include extra data in payload id calculation ([#87](https://github.com/taikoxyz/alethia-reth/issues/87)) ([e42d4b0](https://github.com/taikoxyz/alethia-reth/commit/e42d4b0fd91b6339c87ad0ac4da148a689b3c62f))
* **repo:** align Docker build/runtime base images and ignore worktrees ([637f7a1](https://github.com/taikoxyz/alethia-reth/commit/637f7a150f72fe8d6cc5949a41aebb638a5305cf))
* **repo:** decouple `primitives` from `net` feature ([#85](https://github.com/taikoxyz/alethia-reth/issues/85)) ([69428d8](https://github.com/taikoxyz/alethia-reth/commit/69428d8dfab9281116920c169d05c74718e8c16b))
* **rpc,block:** avoid basefee unwrap; factor error mapping ([#105](https://github.com/taikoxyz/alethia-reth/issues/105)) ([0e2bde4](https://github.com/taikoxyz/alethia-reth/commit/0e2bde448433e23644d76a3b9a4fedcdefcd4e62))
* **rpc:** align taikoAuth batch lookup behavior with taiko-geth ([14b6eef](https://github.com/taikoxyz/alethia-reth/commit/14b6eeffcebe7be68d0603665872c32c3b0e2ffc))
* **rpc:** ensure withdrawals consistency in `eth_getBlockByNumber` response ([#90](https://github.com/taikoxyz/alethia-reth/issues/90)) ([dc179e6](https://github.com/taikoxyz/alethia-reth/commit/dc179e6138ebda069bf4d3f2d27dce60daf122ec))
* **rpc:** ensure withdrawals consistency in eth_getBlockByNumber response ([dc179e6](https://github.com/taikoxyz/alethia-reth/commit/dc179e6138ebda069bf4d3f2d27dce60daf122ec))
* **rpc:** restore backward compatibility for `taikoAuth_txPoolContent` params (regression from eb30aeb) ([#119](https://github.com/taikoxyz/alethia-reth/issues/119)) ([5029777](https://github.com/taikoxyz/alethia-reth/commit/502977785555bd70d7282ee07a3621fa269f6fc3))


### Chores

* **alethia-reth:** enforce docs/clippy standards and refactor taikoAuth tx-pool params ([eb30aeb](https://github.com/taikoxyz/alethia-reth/commit/eb30aeb0754270a3aa4e0b0bb8f42542bd082f3a))
* **block:** add `serde` feature ([#88](https://github.com/taikoxyz/alethia-reth/issues/88)) ([c1b15c4](https://github.com/taikoxyz/alethia-reth/commit/c1b15c4e3e10586c4025277f39868eb2a74ce92f))
* **block:** remove an unnecessary method override for `ConfigureEvm` ([#69](https://github.com/taikoxyz/alethia-reth/issues/69)) ([588e077](https://github.com/taikoxyz/alethia-reth/commit/588e077400e7276304cd907eb0bc679b608b4b51))
* **chainspec:** update `TAIKO_HOODI_HARDFORKS` ([#107](https://github.com/taikoxyz/alethia-reth/issues/107)) ([a8f6232](https://github.com/taikoxyz/alethia-reth/commit/a8f62328350db14ef29b3f11cb5d94ae41cdf56a))
* **chainspec:** update Hoodi Shasta timestamp ([#108](https://github.com/taikoxyz/alethia-reth/issues/108)) ([55b1207](https://github.com/taikoxyz/alethia-reth/commit/55b1207ec4d2cd4d9918b6456d68f8014174cf24))
* **consensus,evm:** harden helers and payload accounting ([3efd144](https://github.com/taikoxyz/alethia-reth/commit/3efd1442f82c2430471b0cd1e6a48a32e6196166))
* **consensus,evm:** harden helpers and payload accounting ([#71](https://github.com/taikoxyz/alethia-reth/issues/71)) ([3efd144](https://github.com/taikoxyz/alethia-reth/commit/3efd1442f82c2430471b0cd1e6a48a32e6196166))
* **consensus:** rename `ANCHOR_V3_GAS_LIMIT` to `ANCHOR_V3_V4_GAS_LIMIT` ([#65](https://github.com/taikoxyz/alethia-reth/issues/65)) ([9d9899d](https://github.com/taikoxyz/alethia-reth/commit/9d9899db9abe0d3bcfaf475d6afc75716df2c741))
* **deps:** bump reth to v1.11.1 ([be4afca](https://github.com/taikoxyz/alethia-reth/commit/be4afca64b2f668571bfeae3a9fffc35f016fbcb))
* **deps:** bump reth to v1.11.3 and align Rust toolchains ([9705d85](https://github.com/taikoxyz/alethia-reth/commit/9705d857c8ae365e6abb6273b843aab88d98ef87))
* **deps:** upgrade reth to v1.11.0 and align related dependencies ([15edc4b](https://github.com/taikoxyz/alethia-reth/commit/15edc4b6c13bc7a9cbf0e026fa329bf30f535139))
* **repo:** align `reth` dependencies to `v1.10.1` ([#97](https://github.com/taikoxyz/alethia-reth/issues/97)) ([20f8584](https://github.com/taikoxyz/alethia-reth/commit/20f8584a682ff12db183179299a935ac19a939aa))
* **repo:** bump `reth` to `v1.10.2` ([#102](https://github.com/taikoxyz/alethia-reth/issues/102)) ([a89ade3](https://github.com/taikoxyz/alethia-reth/commit/a89ade33e6561f121f644f7cb91cb73c6e5063e4))
* **repo:** bump `reth` to `v1.11.1` ([#121](https://github.com/taikoxyz/alethia-reth/issues/121)) ([be4afca](https://github.com/taikoxyz/alethia-reth/commit/be4afca64b2f668571bfeae3a9fffc35f016fbcb))
* **repo:** bump `reth` to `v1.11.2` ([#128](https://github.com/taikoxyz/alethia-reth/issues/128)) ([6909c3a](https://github.com/taikoxyz/alethia-reth/commit/6909c3ae3b8a1a1937190cee0f5e56ce9cb5b560))
* **repo:** bump reth to `v1.11.3` and align Rust toolchains ([#130](https://github.com/taikoxyz/alethia-reth/issues/130)) ([9705d85](https://github.com/taikoxyz/alethia-reth/commit/9705d857c8ae365e6abb6273b843aab88d98ef87))
* **repo:** enforce docs/clippy standards and update `AGENTS.md` ([#118](https://github.com/taikoxyz/alethia-reth/issues/118)) ([eb30aeb](https://github.com/taikoxyz/alethia-reth/commit/eb30aeb0754270a3aa4e0b0bb8f42542bd082f3a))
* **repo:** upgrade `reth` to `v1.11.0` and align related dependencies ([#116](https://github.com/taikoxyz/alethia-reth/issues/116)) ([15edc4b](https://github.com/taikoxyz/alethia-reth/commit/15edc4b6c13bc7a9cbf0e026fa329bf30f535139))


### Code Refactoring

* **block:** extract shared transaction selection logic into `tx_selection` module ([#94](https://github.com/taikoxyz/alethia-reth/issues/94)) ([03e4879](https://github.com/taikoxyz/alethia-reth/commit/03e4879989c412cc5c542c7017dc26b25bfd3455))
* **cli:** use `wait_for_node_exit()` in alethia-reth main ([3edd4d0](https://github.com/taikoxyz/alethia-reth/commit/3edd4d08b5b05e261939ed63f980e0a6a4d05666))
* **main:** use `wait_for_node_exit()` ([#117](https://github.com/taikoxyz/alethia-reth/issues/117)) ([3edd4d0](https://github.com/taikoxyz/alethia-reth/commit/3edd4d08b5b05e261939ed63f980e0a6a4d05666))
* **node-builder:** simplify builder structs and remove unnecessary attributes ([#84](https://github.com/taikoxyz/alethia-reth/issues/84)) ([8b1d020](https://github.com/taikoxyz/alethia-reth/commit/8b1d020f66e5394764cb1ebcc70e2e864b6d973c))
* **repo:** extract `rpc-types` crate, `primitives::taiko` module, and `anchor_constants` behind feature gate ([#129](https://github.com/taikoxyz/alethia-reth/issues/129)) ([03fc092](https://github.com/taikoxyz/alethia-reth/commit/03fc0929b324aff68ee5bc26f1c0a8169b58060b))
* **repo:** improve agent-native readiness with Rust checks and add baseline tests ([#123](https://github.com/taikoxyz/alethia-reth/issues/123)) ([418fe54](https://github.com/taikoxyz/alethia-reth/commit/418fe5400167420cb245f2bf5c26273b4b8e7e86))
* **repo:** introduce minimum scope of dependencies for zkvm usage ([#79](https://github.com/taikoxyz/alethia-reth/issues/79)) ([a3cccc0](https://github.com/taikoxyz/alethia-reth/commit/a3cccc0dd6cb76a0b82f929d82db1a7199c247eb))
* **repo:** modularize core modules and harden CI/agent workflows ([ead6ae0](https://github.com/taikoxyz/alethia-reth/commit/ead6ae0b71fd1186a838e42c36b7e9cc81582e19))
* **repo:** simplify some implementation ([#83](https://github.com/taikoxyz/alethia-reth/issues/83)) ([8871786](https://github.com/taikoxyz/alethia-reth/commit/887178653bc0a277a19c05c5b4a4270b5a10109f))
* **repo:** split `auth`/`validation`/`tx-selection`/`builder` into focused modules ([#124](https://github.com/taikoxyz/alethia-reth/issues/124)) ([ead6ae0](https://github.com/taikoxyz/alethia-reth/commit/ead6ae0b71fd1186a838e42c36b7e9cc81582e19))
* **reth:** clean up tx selection and auth rpc tests ([#125](https://github.com/taikoxyz/alethia-reth/issues/125)) ([a575e62](https://github.com/taikoxyz/alethia-reth/commit/a575e625374de3403df8517069626d007102cfc8))
* **rpc:** replace TaikoEthApi newtype with type alias ([#82](https://github.com/taikoxyz/alethia-reth/issues/82)) ([a011964](https://github.com/taikoxyz/alethia-reth/commit/a0119642a88c47acac42471c2585bbb9b42a9110))
* **rpc:** use payload builder resolve path for `wait_for_built_payload` ([#72](https://github.com/taikoxyz/alethia-reth/issues/72)) ([bc8a18f](https://github.com/taikoxyz/alethia-reth/commit/bc8a18f97eb14542fa14bea4c8c3501d911419a8))
* simplify builder structs and remove unnecessary attributes ([8b1d020](https://github.com/taikoxyz/alethia-reth/commit/8b1d020f66e5394764cb1ebcc70e2e864b6d973c))


### Performance Improvements

* **repo:** reduce allocations and remove base-fee unwraps across `consensus`/`block`/`primitives` ([#106](https://github.com/taikoxyz/alethia-reth/issues/106)) ([c7fc51d](https://github.com/taikoxyz/alethia-reth/commit/c7fc51d67b289cf2895fb0214d23583ccc1cccbe))
* **rpc,payload,block,db:** reduce cloning and preallocate lists ([#104](https://github.com/taikoxyz/alethia-reth/issues/104)) ([f765312](https://github.com/taikoxyz/alethia-reth/commit/f765312a8ad05a9b609630fd7f25f36710b50fc7))
* **rpc:** align batch last-block scan optimization and head uncertainty logic  ([#109](https://github.com/taikoxyz/alethia-reth/issues/109)) ([d5a6b6a](https://github.com/taikoxyz/alethia-reth/commit/d5a6b6aca5b38ddcab4f134285b13c23095869d1))

## [0.6.0](https://github.com/taikoxyz/alethia-reth/compare/v0.5.0...v0.6.0) (2025-11-22)


### Features

* **chainspec:** check Shasta activation based on timestamp ([#49](https://github.com/taikoxyz/alethia-reth/issues/49)) ([361bbdf](https://github.com/taikoxyz/alethia-reth/commit/361bbdfe9028477ccd1bf95ac9d16c46a7cc6337))
* **chainspec:** introduce `devnet_shasta_timestamp` flag && update `anchorV4` selector ([#51](https://github.com/taikoxyz/alethia-reth/issues/51)) ([3d4332c](https://github.com/taikoxyz/alethia-reth/commit/3d4332c94380974771076d9bf2f6004e849bfd81))
* **chainspec:** remove London check from Shasta activation checks ([#53](https://github.com/taikoxyz/alethia-reth/issues/53)) ([8660384](https://github.com/taikoxyz/alethia-reth/commit/8660384688e11ae85aa9defd3fb499464eb7bcc3))
* **chainspec:** update devnet genesis json ([#52](https://github.com/taikoxyz/alethia-reth/issues/52)) ([89831d1](https://github.com/taikoxyz/alethia-reth/commit/89831d1ddbe0cb9b187ef012175237775f6e31a2))
* **chainspec:** update devnet genesis JSON ([#63](https://github.com/taikoxyz/alethia-reth/issues/63)) ([bda7c4a](https://github.com/taikoxyz/alethia-reth/commit/bda7c4a4d1dfc60b612beb01e53a1a640611c315))
* **consensus:** add first post-genesis block check in `calculate_next_block_eip4396_base_fee` ([#61](https://github.com/taikoxyz/alethia-reth/issues/61)) ([40dbd81](https://github.com/taikoxyz/alethia-reth/commit/40dbd81ab149fd3ecf3b6ac51b7534e35b8e4828))
* **consensus:** fix an issue in `validate_header_against_parent` ([#62](https://github.com/taikoxyz/alethia-reth/issues/62)) ([b571c20](https://github.com/taikoxyz/alethia-reth/commit/b571c20e97b21bc9d58e2e1bd51eac63fbd18a21))
* **consensus:** introduce protocol `MIN_BASE_FEE` and `MAX_BASE_FEE` for Shasta blocks ([#46](https://github.com/taikoxyz/alethia-reth/issues/46)) ([9556014](https://github.com/taikoxyz/alethia-reth/commit/95560140030697d31a6a7e067b90977ba5417779))
* **consensus:** remove the latest `anchorV4` change introduced in protocol [#20304](https://github.com/taikoxyz/alethia-reth/issues/20304) ([#59](https://github.com/taikoxyz/alethia-reth/issues/59)) ([0e22cd5](https://github.com/taikoxyz/alethia-reth/commit/0e22cd5ac469508d5c2ef377f1f51c4696946471))
* **consensus:** update `anchorV4` based on protocol [#20304](https://github.com/taikoxyz/alethia-reth/issues/20304) ([#58](https://github.com/taikoxyz/alethia-reth/issues/58)) ([14b1a5f](https://github.com/taikoxyz/alethia-reth/commit/14b1a5ffb6262ef8cfc7405f1461e947b6236bf5))
* **repo:** bump `reth` dependency to `v1.9.3` ([#64](https://github.com/taikoxyz/alethia-reth/issues/64)) ([6ff4dea](https://github.com/taikoxyz/alethia-reth/commit/6ff4dea33acf33851d1c5d320d064c5bd4ad1d50))
* **rpc:** introduce `taiko_lastBlockIDByBatchID` RPC method ([#56](https://github.com/taikoxyz/alethia-reth/issues/56)) ([d1f8a02](https://github.com/taikoxyz/alethia-reth/commit/d1f8a02af0e8311ceb3d17b415076840699d5de3))
* **rpc:** update `anchorV4` params decoder ([#57](https://github.com/taikoxyz/alethia-reth/issues/57)) ([12fadbe](https://github.com/taikoxyz/alethia-reth/commit/12fadbe0909a12be09a906a340733e7afcfe7c83))


### Chores

* **chainspec:** update devnet genesis json ([#55](https://github.com/taikoxyz/alethia-reth/issues/55)) ([82b5f9a](https://github.com/taikoxyz/alethia-reth/commit/82b5f9a08fbe8917d269e3fe351e0d2f9e5012ee))

## [0.5.0](https://github.com/taikoxyz/alethia-reth/compare/v0.4.0...v0.5.0) (2025-10-27)


### Features

* **consensus:** changes based on protocol [#20413](https://github.com/taikoxyz/alethia-reth/issues/20413) ([#44](https://github.com/taikoxyz/alethia-reth/issues/44)) ([28d7473](https://github.com/taikoxyz/alethia-reth/commit/28d7473d7380f5972dab6b8644416cbd97584c19))
* **consensus:** improve `EIP-4396` calculation ([#32](https://github.com/taikoxyz/alethia-reth/issues/32)) ([569500d](https://github.com/taikoxyz/alethia-reth/commit/569500dd7e6a17445122507dd65c22d157c6ee4f))
* **repo:** always use `alethia-reth` as package name ([94ac428](https://github.com/taikoxyz/alethia-reth/commit/94ac4281752e68b8f135c23a083b7c4d05ffa6ca))


### Bug Fixes

* **repo:** fix workflows and release-please ([#39](https://github.com/taikoxyz/alethia-reth/issues/39)) ([4836da9](https://github.com/taikoxyz/alethia-reth/commit/4836da99d721a66b93772bba39e2b8ab65871222))


### Chores

* **chainspec:** remove `Hekla` and introduce `Tolba` network ([#35](https://github.com/taikoxyz/alethia-reth/issues/35)) ([2937d0a](https://github.com/taikoxyz/alethia-reth/commit/2937d0a0f68ab95848d26db928e8e107ec51d997))
* **chainspec:** rename `tolba` network to `taiko-hoodi` ([#43](https://github.com/taikoxyz/alethia-reth/issues/43)) ([3df171e](https://github.com/taikoxyz/alethia-reth/commit/3df171ea89777e45fb2ff7bcc24a31c3ee1ee26d))
* **chainspec:** update devnet genesis JSON ([#45](https://github.com/taikoxyz/alethia-reth/issues/45)) ([fecf7f1](https://github.com/taikoxyz/alethia-reth/commit/fecf7f1c069d85e5fd1906252488d756bf4397a8))
* **chainspec:** update Shasta devnet genesis JSON ([#26](https://github.com/taikoxyz/alethia-reth/issues/26)) ([14da7bd](https://github.com/taikoxyz/alethia-reth/commit/14da7bd2406bbba65e77ae2536273cf0b8b25ee7))
* **repo:** always use `alethia-reth` as package name ([#28](https://github.com/taikoxyz/alethia-reth/issues/28)) ([94ac428](https://github.com/taikoxyz/alethia-reth/commit/94ac4281752e68b8f135c23a083b7c4d05ffa6ca))
* **repo:** introduce `AGENTS.md` ([#34](https://github.com/taikoxyz/alethia-reth/issues/34)) ([7dbd4fc](https://github.com/taikoxyz/alethia-reth/commit/7dbd4fc03e2fef913e98cafa37f77a5eca552ef2))
* **repo:** introduce `justfile` ([#33](https://github.com/taikoxyz/alethia-reth/issues/33)) ([6c8fd92](https://github.com/taikoxyz/alethia-reth/commit/6c8fd92a1d5871bec915e3e0b3de82aeaa8e5244))
* **repo:** update `Cargo.lock` ([#41](https://github.com/taikoxyz/alethia-reth/issues/41)) ([8cf2220](https://github.com/taikoxyz/alethia-reth/commit/8cf2220c22510f60aa88f580d8703100c3d0eba9))
* **repo:** update project type in `release-please-config.json` ([#29](https://github.com/taikoxyz/alethia-reth/issues/29)) ([699930f](https://github.com/taikoxyz/alethia-reth/commit/699930f0ae2f7e5f9fa73ae94ea9d025326c9f62))


### Documentation

* **repo:** update `README` for using `just test` ([#36](https://github.com/taikoxyz/alethia-reth/issues/36)) ([fe211c2](https://github.com/taikoxyz/alethia-reth/commit/fe211c2bd6a7ba7fac9fce7500946488ec89091b))


### Code Refactoring

* **repo:** refine workspace layout by modularizing crates ([#37](https://github.com/taikoxyz/alethia-reth/issues/37)) ([a9f7cfe](https://github.com/taikoxyz/alethia-reth/commit/a9f7cfee9fc6d950eee54628786c808bcf313cf6))
* **repo:** rename the `alethia-reth` crate to `alethia-reth-node` ([#38](https://github.com/taikoxyz/alethia-reth/issues/38)) ([8fce9a5](https://github.com/taikoxyz/alethia-reth/commit/8fce9a5d3b8f0b8b422de9d8c5889fbb067a759d))


### Workflow

* **repo:** add claude workflows ([#27](https://github.com/taikoxyz/alethia-reth/issues/27)) ([01cdc56](https://github.com/taikoxyz/alethia-reth/commit/01cdc563552290785073fdbdd1e4f10c416d0941))
* **repo:** add timeout to docker build ([68ae907](https://github.com/taikoxyz/alethia-reth/commit/68ae907fe83bdc405d94d1a51e5ebdef44f60ae6))
* **repo:** add timeout to docker build ([114976d](https://github.com/taikoxyz/alethia-reth/commit/114976d66d32bc13b8eb5775b28174244e119bf1))
* **repo:** more improvements ([fa42db7](https://github.com/taikoxyz/alethia-reth/commit/fa42db7e3f4a449c3849abf5d5b9c7653fa22bf7))

## [0.4.0](https://github.com/taikoxyz/alethia-reth/compare/v0.3.0...v0.4.0) (2025-09-24)


### Features

* **chainspec:** update devnet genesis JSON ([#14](https://github.com/taikoxyz/alethia-reth/issues/14)) ([2e9b37c](https://github.com/taikoxyz/alethia-reth/commit/2e9b37c9aa5bc3de19eba675a5e62ed416770f71))
* **chainspec:** update devnet Shasta fork height to `10` ([#20](https://github.com/taikoxyz/alethia-reth/issues/20)) ([79a5fa1](https://github.com/taikoxyz/alethia-reth/commit/79a5fa1aac1ed165d343f738bc9cd61c5a4a40ec))
* **consensus:** introduce `Shasta` hardfork ([#3](https://github.com/taikoxyz/alethia-reth/issues/3)) ([01d1262](https://github.com/taikoxyz/alethia-reth/commit/01d12620a873ab386255cb7d5514e811ce0a451c))
* **dep:** bump `reth` to `v1.7.0` and simplify type signature ([#7](https://github.com/taikoxyz/alethia-reth/issues/7)) ([deb36fe](https://github.com/taikoxyz/alethia-reth/commit/deb36fe56998a5f0b2371c7760e9ead1e371f90a))
* **rpc:** changes based on `taiko-geth` [#451](https://github.com/taikoxyz/alethia-reth/issues/451) ([#21](https://github.com/taikoxyz/alethia-reth/issues/21)) ([106ac23](https://github.com/taikoxyz/alethia-reth/commit/106ac234121ff5790e2856b469393d675f18f134))
* **rpc:** introduce `find_last_block_number_by_batch_id` ([#12](https://github.com/taikoxyz/alethia-reth/issues/12)) ([d822c4b](https://github.com/taikoxyz/alethia-reth/commit/d822c4b03e6251456665a359791999c7fcee6d25))
* **rpc:** introduce `taiko_setBatchToLastBlock` and `taiko_lastL1OriginByBatchID` RPC methods for Shasta protocol ([#11](https://github.com/taikoxyz/alethia-reth/issues/11)) ([4338b00](https://github.com/taikoxyz/alethia-reth/commit/4338b00fdd54f746d1337849eb49b39c10ef2489))


### Bug Fixes

* **chainspec:** fix devnet genesis JSON ([#10](https://github.com/taikoxyz/alethia-reth/issues/10)) ([0216d7e](https://github.com/taikoxyz/alethia-reth/commit/0216d7e0ede67b1a57a141cf18b8cce863a97a9b))
* **repo:** Update docker workflow ([263e4ca](https://github.com/taikoxyz/alethia-reth/commit/263e4ca8ed3567e8906841bb2ba9296a3ce2a219))
* use job-index for artifact names to avoid forward slash ([3b187f6](https://github.com/taikoxyz/alethia-reth/commit/3b187f6701660cfd7bb18381ccd5575d6dfbdf0b))
* use platform pair sanitization like taiko-mono ([8d46911](https://github.com/taikoxyz/alethia-reth/commit/8d46911d0d3d56d801c597b192efe0848dfef671))


### Chores

* **chainspec:** update devnet genesis JSON ([#19](https://github.com/taikoxyz/alethia-reth/issues/19)) ([17b080b](https://github.com/taikoxyz/alethia-reth/commit/17b080bca7411ab1a853c2e5d4eb3a7bf3c3c2b2))
* **chainspec:** update devnet genesis JSON ([#9](https://github.com/taikoxyz/alethia-reth/issues/9)) ([41b965f](https://github.com/taikoxyz/alethia-reth/commit/41b965f120bcabadde6acd1eba538593e36b3c5e))
* **ci:** remove workflows before transition ([#5](https://github.com/taikoxyz/alethia-reth/issues/5)) ([b8dc379](https://github.com/taikoxyz/alethia-reth/commit/b8dc379fc4ebc73968df7fe71b9ef092e3c186fb))
* **ci:** update `docker-build` workflow ([#22](https://github.com/taikoxyz/alethia-reth/issues/22)) ([d24d693](https://github.com/taikoxyz/alethia-reth/commit/d24d693b7a58312d6ab28fd9daaac45fdb8bff2f))
* **repo:** add multi-arch build separately on architecture-specific runners ([61292b8](https://github.com/taikoxyz/alethia-reth/commit/61292b8205de7297317722b98ab2d471e240acf1))
* **repo:** migrate Docker builds to Google Artifact Registry ([#13](https://github.com/taikoxyz/alethia-reth/issues/13)) ([fa79b9e](https://github.com/taikoxyz/alethia-reth/commit/fa79b9e15d2aa763dfb075dfbbc4c23ec0040f5b))
* **repo:** migrate workflows ([#18](https://github.com/taikoxyz/alethia-reth/issues/18)) ([6c7ccba](https://github.com/taikoxyz/alethia-reth/commit/6c7ccba6205ae5d3689b253bacd0a37e2eb1f6c2))
* **repo:** release please token update ([#17](https://github.com/taikoxyz/alethia-reth/issues/17)) ([e7f12ce](https://github.com/taikoxyz/alethia-reth/commit/e7f12ce3c36a59ca02ee5660d085e380c980e4d3))
* **repo:** update builds to run separately on architecture-specific runners ([3b10dfa](https://github.com/taikoxyz/alethia-reth/commit/3b10dfaa5e068fc7393e3a4ab257d047d0321d9a))

## [0.3.0](https://github.com/taikoxyz/alethia-reth/compare/v0.2.0...v0.3.0) (2025-09-03)


### Features

* add `StoredL1OriginTable` table ([c81b0a2](https://github.com/taikoxyz/alethia-reth/commit/c81b0a2a1ec44d98207e272801bb89fd730acfdb))
* add Auth RPCs ([e9b4dd6](https://github.com/taikoxyz/alethia-reth/commit/e9b4dd60979197490318eb424b1aa27f05309375))
* add tx_pool_content_with_min_tip ([79cde25](https://github.com/taikoxyz/alethia-reth/commit/79cde25c37d641205f7fb1188c35e27789c69404))
* **block:** use `load_cache_account` to load `TAIKO_GOLDEN_TOUCH_ADDRESS` account ([011d72f](https://github.com/taikoxyz/alethia-reth/commit/011d72f7aa0862a0867a2ff8d35d9a73be1bce1a))
* **chainspec:** improve chainspec pkg ([730faa9](https://github.com/taikoxyz/alethia-reth/commit/730faa93aab904655317e6495d99b4b6a1ef63b6))
* **chainspec:** introduce `TaikoExecutorSpec` trait ([#29](https://github.com/taikoxyz/alethia-reth/issues/29)) ([50d81fd](https://github.com/taikoxyz/alethia-reth/commit/50d81fda88fda7b15e5b6351e1f7115f522af6a1))
* **chainspec:** introduce `TaikoHardforks` trait ([fcb5e4e](https://github.com/taikoxyz/alethia-reth/commit/fcb5e4e89149ecb39b75014271f986ce99d67b30))
* **chainspec:** introduce `TaikoSpecId` ([#48](https://github.com/taikoxyz/alethia-reth/issues/48)) ([fabe734](https://github.com/taikoxyz/alethia-reth/commit/fabe734c01182cda6e0c0ef5ad81a08b1cd2e17d))
* **chainspec:** introduce Hekla testnet chainspec ([e83b5d0](https://github.com/taikoxyz/alethia-reth/commit/e83b5d0bec4b9b54da1eb92e012fa1a9e4fb2273))
* **claude:** fix claude workflow and add taiko-reth-developer agent ([#46](https://github.com/taikoxyz/alethia-reth/issues/46)) ([b329d93](https://github.com/taikoxyz/alethia-reth/commit/b329d9359315ea6fae413416f31a16a4fcc5729a))
* **cli:** improve `cli` pkg comments ([e3cf865](https://github.com/taikoxyz/alethia-reth/commit/e3cf8655773fe2ebcaa2df2e3ca3fd10bee1afc1))
* **consensus:** improve `anchor` selector constants ([#52](https://github.com/taikoxyz/alethia-reth/issues/52)) ([fdbe004](https://github.com/taikoxyz/alethia-reth/commit/fdbe004ae6381e0c27095543cd14c49238f87a81))
* **consensus:** introduce `validate_against_parent_eip4936_base_fee` check ([8d50d47](https://github.com/taikoxyz/alethia-reth/commit/8d50d478301cb15121153bfb3c5c68c132868a75))
* **consensus:** introduce `validate_anchor_transaction_in_block` for `TaikoBeaconConsensus` ([#47](https://github.com/taikoxyz/alethia-reth/issues/47)) ([c22afcb](https://github.com/taikoxyz/alethia-reth/commit/c22afcb12fbde4ffc69151aced0a2b8551c09b85))
* **db:** improve `StoredL1Origin` `Compact` impl ([444f922](https://github.com/taikoxyz/alethia-reth/commit/444f9228eda60d3602afa47458a85503461dad28))
* **eth:** introduce `tx.commit` after db operation ([4683302](https://github.com/taikoxyz/alethia-reth/commit/4683302329337115ea47e25ead9a3e8326abc35f))
* **evm:** better `extra_execution_ctx` error handling ([ef4707c](https://github.com/taikoxyz/alethia-reth/commit/ef4707c3055dca0f6f56e9374c4d8606f5342759))
* **evm:** improve `Anchor` checks in handler ([#36](https://github.com/taikoxyz/alethia-reth/issues/36)) ([eec6204](https://github.com/taikoxyz/alethia-reth/commit/eec6204905c60e1e298d478a738065a1c2d44d9f))
* **evm:** improve `Anchor` transaction checks ([#35](https://github.com/taikoxyz/alethia-reth/issues/35)) ([89e9918](https://github.com/taikoxyz/alethia-reth/commit/89e9918c3151b817bdbeea33d60e1b3a5cc73016))
* **evm:** improve `Handler` ([efa9909](https://github.com/taikoxyz/alethia-reth/commit/efa9909e353603494c9de04f4df6dab415b10038))
* **evm:** improve `validate_against_state_and_deduct_caller` ([#19](https://github.com/taikoxyz/alethia-reth/issues/19)) ([9aee6fc](https://github.com/taikoxyz/alethia-reth/commit/9aee6fc3c262fd7e51d51e34af8f0459ff6890c1))
* **evm:** improve anchor transaction handling ([95f4403](https://github.com/taikoxyz/alethia-reth/commit/95f44034578a1b17194ce1403e91d35defc50379))
* **evm:** improve nonce checks in `reimburse_caller` ([#34](https://github.com/taikoxyz/alethia-reth/issues/34)) ([4205639](https://github.com/taikoxyz/alethia-reth/commit/420563922f8201228c091ab564f5bb9b909bb093))
* **evm:** introduce `extra_execution_ctx` ([31c8caa](https://github.com/taikoxyz/alethia-reth/commit/31c8caa38954cd7797aba4a3344ce9d45c0aaab4))
* **evm:** introduce more `inline` methods ([c8cbf3c](https://github.com/taikoxyz/alethia-reth/commit/c8cbf3cf44b1716928cb83712431fe2e3052f888))
* **evm:** more updates for `EvmHandler` to align the `taiko-geth` checks ([#20](https://github.com/taikoxyz/alethia-reth/issues/20)) ([62f6e39](https://github.com/taikoxyz/alethia-reth/commit/62f6e3938c2fd26e473224b8571cdc256905f7bc))
* **evm:** remove some unused code ([bbd7340](https://github.com/taikoxyz/alethia-reth/commit/bbd73403689d3f9c36706fcb8785bee5b96c7518))
* **executor:** add `execute_block` method with transaction validation for `prover` ([#58](https://github.com/taikoxyz/alethia-reth/issues/58)) ([ba2835f](https://github.com/taikoxyz/alethia-reth/commit/ba2835fd0e6f0bac37ee1430e7804843bce0991e))
* **factory:** decode `basefee_share_pctg` from `extra_data` ([23fd33e](https://github.com/taikoxyz/alethia-reth/commit/23fd33e9caa6ecc8eb00cc06dcbb07e8a0e15145))
* fix compiler error ([a68be33](https://github.com/taikoxyz/alethia-reth/commit/a68be33f3507813248ba79c651dcfc978607173c))
* implement `add_ons` later ([ad3bd4c](https://github.com/taikoxyz/alethia-reth/commit/ad3bd4cf3e11dbc5c264b485406c6b0b7b5df447))
* implement `PayloadBuilder` ([6f469c2](https://github.com/taikoxyz/alethia-reth/commit/6f469c23d517b9413ad22611986ad22836043796))
* implement `PayloadBuilderAttributes` ([c4ab8c0](https://github.com/taikoxyz/alethia-reth/commit/c4ab8c0c926dd266f485ac8a040198fb334b8c80))
* implement `taiko_payload` ([507161b](https://github.com/taikoxyz/alethia-reth/commit/507161befbdd32b1ee521c40aa007acc8a4b44e0))
* implement DebugNode for TaikoNode ([a16fb96](https://github.com/taikoxyz/alethia-reth/commit/a16fb9601f29fd31485648a498ea09521502257f))
* implement TaikoAddOns ([52600b1](https://github.com/taikoxyz/alethia-reth/commit/52600b1cbdddf378f9842e14e7a53a7741f97e9a))
* improve block assembler ([8e7049a](https://github.com/taikoxyz/alethia-reth/commit/8e7049a032b1a676035a696966b7e3e06eb6c12c))
* improve engine API ([6045379](https://github.com/taikoxyz/alethia-reth/commit/6045379564e6b38479811962ca9197af5823d165))
* improve TaikoPayloadBuilder ([3d900d1](https://github.com/taikoxyz/alethia-reth/commit/3d900d1c3766436b65a494f7a04f64b3efecae25))
* initial commit ([70f7ebb](https://github.com/taikoxyz/alethia-reth/commit/70f7ebbff5761d96136d816b32e64f56904a3a88))
* introduce `chainspec` ([6c40ccc](https://github.com/taikoxyz/alethia-reth/commit/6c40ccce0cdff98998bb0ca2042c1095b83b1ad1))
* introduce `cli` package ([ebae161](https://github.com/taikoxyz/alethia-reth/commit/ebae16187355d108cf58ee4249ba8e9ddf23dbcb))
* introduce `cli` package ([70bd39d](https://github.com/taikoxyz/alethia-reth/commit/70bd39d74d46fa64ba0c719ca404c7befa8d116c))
* introduce `COMPRESSION_ESTIMATION_SAFTY_COEF` ([95da36c](https://github.com/taikoxyz/alethia-reth/commit/95da36cd67f5ac4b3938b47ff12dec22a7eebd74))
* introduce `TaikoApiError::GethNotFound ` ([52168f4](https://github.com/taikoxyz/alethia-reth/commit/52168f4638f8dbdf4ff92dc4b3885b2a98be5464))
* introduce `TaikoBlockExecutor` ([694d0d1](https://github.com/taikoxyz/alethia-reth/commit/694d0d1f5bc43e89f6e7c4fb43c8b41925e6f536))
* introduce `TaikoChainSpec` ([34ec64e](https://github.com/taikoxyz/alethia-reth/commit/34ec64eba0bf397b555bb967f3cf33a09bca3831))
* introduce `TaikoChainSpecParser` ([5762ee6](https://github.com/taikoxyz/alethia-reth/commit/5762ee6533780ae57a14c1318d91102214cad728))
* introduce `TaikoConsensusBuilder` ([b4fc3aa](https://github.com/taikoxyz/alethia-reth/commit/b4fc3aab1e7e444df200fd81bee2fc94006e85df))
* introduce `TaikoEngineApiBuilder` ([fd8042c](https://github.com/taikoxyz/alethia-reth/commit/fd8042cd910239c3b127fde188822798ebda2354))
* introduce `TaikoEthApi` ([f9ba4e2](https://github.com/taikoxyz/alethia-reth/commit/f9ba4e2f31ba12467ba887f501a97520a2892b14))
* introduce `TaikoExecutionData` ([1706435](https://github.com/taikoxyz/alethia-reth/commit/1706435281d1219c2d61a300430510595b19bdb3))
* introduce `TaikoNextBlockEnvAttributes` ([9059378](https://github.com/taikoxyz/alethia-reth/commit/905937838f3d4d38e0ef698b2d7c23278033dff4))
* introduce consensus validation ([c1e4f72](https://github.com/taikoxyz/alethia-reth/commit/c1e4f7294617abe50daffc8ec26ed78623da0d22))
* introduce devnet json ([23cbd80](https://github.com/taikoxyz/alethia-reth/commit/23cbd8004a86c40b70e3cd019a711dd9e6fac973))
* introduce TaikoChainSpec ([d04ad7d](https://github.com/taikoxyz/alethia-reth/commit/d04ad7d6997bc1054e3cba8c9b84e152bca090b8))
* introduce TaikoExtApi ([0ac9836](https://github.com/taikoxyz/alethia-reth/commit/0ac983690fab09808605d997d651e803cf3459cb))
* **payload:** compatibility changes for `TaikoExecutionData` ([ba3ea3d](https://github.com/taikoxyz/alethia-reth/commit/ba3ea3d462ffb76e4cfa7e344787d75f7ea6178c))
* **payload:** improve `withdrawals` checks ([dabec5e](https://github.com/taikoxyz/alethia-reth/commit/dabec5e7c2a584b453037507d6873b5c5aa30ca6))
* **payload:** use `alloy_primitives::Bytes` ([6a11c4a](https://github.com/taikoxyz/alethia-reth/commit/6a11c4a91376bb409fe898cbdb68790ebd56411e))
* remove an unused file ([2554523](https://github.com/taikoxyz/alethia-reth/commit/25545238d032f7bdad9440980cb24924f9cfedf8))
* **repo:** improve error handling ([bcb6a0b](https://github.com/taikoxyz/alethia-reth/commit/bcb6a0b76ea996cd7891f1cae195e8e3169e88b6))
* **rpc:** implement `txPoolContentWithMinTip` API ([c6e83ef](https://github.com/taikoxyz/alethia-reth/commit/c6e83efbf46e1c1b8d3902cb8dd4d95c012b8651))
* **rpc:** improve `TaikoEngineApi` APIs ([d527ff9](https://github.com/taikoxyz/alethia-reth/commit/d527ff9f9b7b684ec902e6f39b44e7509a4c81ea))
* **rpc:** improve block hash fetching ([b2ecf0d](https://github.com/taikoxyz/alethia-reth/commit/b2ecf0de1a135b64a31f471e5b5fc8108254a97f))
* **rpc:** improve state provider error handling ([4b30a6b](https://github.com/taikoxyz/alethia-reth/commit/4b30a6b39972e1c5c4bfd794e20809facd152053))
* **rpc:** introduce `taikoAuth_setL1OriginSignature` RPC ([e7c163a](https://github.com/taikoxyz/alethia-reth/commit/e7c163a04d7938c99f6e159f8a914bbca07e56a1))
* **rpc:** remove an unnecessary constant `COMPRESSION_ESTIMATION_SAFETY_COEF` ([#51](https://github.com/taikoxyz/alethia-reth/issues/51)) ([5e336ee](https://github.com/taikoxyz/alethia-reth/commit/5e336ee002817bbebb9edc428b137dd34e363514))
* **rpc:** rename `L1Origin` to `RpcL1Origin` ([f6194c1](https://github.com/taikoxyz/alethia-reth/commit/f6194c164b48cef64c967c4057f9ed3eb194bf03))
* **rpc:** use `GethNotFound` when no item found in database ([8a08ed2](https://github.com/taikoxyz/alethia-reth/commit/8a08ed2fa8a6691fe7798991120ecd102448dc7b))
* two more impls ([75e9d8c](https://github.com/taikoxyz/alethia-reth/commit/75e9d8c834e1c5ae163327d43b809a6fcb49343d))
* update `build_evm` ([e120516](https://github.com/taikoxyz/alethia-reth/commit/e120516763fb786a7219196a35d700680e3ec5f6))
* update `TaikoEngineApi` ([8b40007](https://github.com/taikoxyz/alethia-reth/commit/8b400076fbef3202d5cfb34cab2c43b7ad5c677f))
* update `TaikoEngineValidator` ([c7602e0](https://github.com/taikoxyz/alethia-reth/commit/c7602e060644eaa6b2976c624e7a4e78fbf6837b))
* update evm creation ([b45c339](https://github.com/taikoxyz/alethia-reth/commit/b45c33904910a75010e8d9710a5cd8cdfc116edb))
* update execution ([8ddcaec](https://github.com/taikoxyz/alethia-reth/commit/8ddcaec83139b50981529bded6ec5ad76aca4456))
* update factory ([8e69190](https://github.com/taikoxyz/alethia-reth/commit/8e691907457563c0bb2e5f3ab43b750ab0321f7e))
* update fork_choice_updated_v2 ([8a07146](https://github.com/taikoxyz/alethia-reth/commit/8a07146ed7477999a079a6ffdc058c6667989931))
* update l1Origin APIs ([5be6c89](https://github.com/taikoxyz/alethia-reth/commit/5be6c890d0515f5f1fe1b02348f6777d4bd930a3))
* update lib.rs ([7f827ba](https://github.com/taikoxyz/alethia-reth/commit/7f827ba009a1b00b2697f639a742def31a4c0e3e))
* update namespace ([7d78977](https://github.com/taikoxyz/alethia-reth/commit/7d78977b208dc097a6083774fed697519a99d347))
* update payload ([f075fb5](https://github.com/taikoxyz/alethia-reth/commit/f075fb5e530cd9d5a4950b8a60a49dbeb751d060))
* update payload id ([b33b05b](https://github.com/taikoxyz/alethia-reth/commit/b33b05b7408a89abcd6da3d2ac49fbff2e3a407b))
* update payload input ([fa40bc2](https://github.com/taikoxyz/alethia-reth/commit/fa40bc2b6cb728ed6572be5d3d377be95a0a34e4))
* update Provider ([107b1b1](https://github.com/taikoxyz/alethia-reth/commit/107b1b1f7a924f4896a069d2bad0960997299fee))
* update TaikoAddOns ([a657e13](https://github.com/taikoxyz/alethia-reth/commit/a657e13277f097a48649683e2020f47e690815a7))
* use `BuildOutcome::Freeze` for payload builder ([ef116f6](https://github.com/taikoxyz/alethia-reth/commit/ef116f65699e79a2f2316fd7380f948ad578117a))
* use `TaikoEngineApiServer` trait ([f4aec97](https://github.com/taikoxyz/alethia-reth/commit/f4aec97c659bff26ffb17928776776ae59a85ae6))
* use `TaikoPayloadBuilderBuilder` ([4234a29](https://github.com/taikoxyz/alethia-reth/commit/4234a29f2887377768a03c89a24e2c1a8370f7e6))


### Bug Fixes

* **evm:** fix `reimburse_caller` implementation in EVM handler ([#17](https://github.com/taikoxyz/alethia-reth/issues/17)) ([238b4d9](https://github.com/taikoxyz/alethia-reth/commit/238b4d9cc4211c6eb0a926b99700d515df002c18))
* **evm:** fix a potential panic for `taiko_revm_spec` ([#54](https://github.com/taikoxyz/alethia-reth/issues/54)) ([5f4dba5](https://github.com/taikoxyz/alethia-reth/commit/5f4dba5fe67a555832f88fc03a2b4539df9fbfdc))
* **evm:** fix basefee sharing ([eba256a](https://github.com/taikoxyz/alethia-reth/commit/eba256a48a2e650c8170a5390622fe64ba8a5bc0))
* **evm:** touch `treasury_account` in `reward_beneficiary` ([2e51bce](https://github.com/taikoxyz/alethia-reth/commit/2e51bce7074e0d197500ad18555593b75b963be3))
* **factory:** fix `golden_touch_address_initialial_nonce` before execution ([33ddd2d](https://github.com/taikoxyz/alethia-reth/commit/33ddd2d359f2bedc8b46d7d45cb95f707ecd1ba0))
* fix `evm_env` ([e085cb6](https://github.com/taikoxyz/alethia-reth/commit/e085cb601cff99a71aba50b0cb7bbaf61a0ba39a))
* fix hex decoding ([9f7d804](https://github.com/taikoxyz/alethia-reth/commit/9f7d80464e2cde3d1bee9474e463ec8927455435))
* fix mainnet genesis JSON ([101fb28](https://github.com/taikoxyz/alethia-reth/commit/101fb284d0244455bd1979e6c9b0fdcc598f1d6a))
* fix RPC return types ([473cd19](https://github.com/taikoxyz/alethia-reth/commit/473cd199f6ea06459a2d64f936a56a4bbc9a32d5))
* **repo:** fix a typo in `Cargo.toml` ([#15](https://github.com/taikoxyz/alethia-reth/issues/15)) ([b70eda7](https://github.com/taikoxyz/alethia-reth/commit/b70eda70de15d74e333d9c8d36641025138596c3))
* **rpc:** fix state provider database in `tx_pool_content_with_min_tip` RPC ([d588a65](https://github.com/taikoxyz/alethia-reth/commit/d588a65c341cbf821f7c88beb08b262d5c129027))
* **rpc:** improve `set_head_l1_origin` return type ([152d020](https://github.com/taikoxyz/alethia-reth/commit/152d02086efefd4e3918fcc04ac98742a17cdd06))


### Chores

* **bin:** update comments in `main.rs` ([689e68a](https://github.com/taikoxyz/alethia-reth/commit/689e68a5607fb798400f29c4e761f86c463f3eee))
* **block:** add some comments for `execute_block` ([#59](https://github.com/taikoxyz/alethia-reth/issues/59)) ([ad1028a](https://github.com/taikoxyz/alethia-reth/commit/ad1028aa5ab556878565345e8bdccbe0576b69d7))
* **ci:** add `Dockerfile` ([4227b25](https://github.com/taikoxyz/alethia-reth/commit/4227b258bed79bbbb2c9b4022a4c921cd493b499))
* **ci:** build `linux/arm64` images in CI ([#44](https://github.com/taikoxyz/alethia-reth/issues/44)) ([e632c49](https://github.com/taikoxyz/alethia-reth/commit/e632c49d787fdf4f2aeae4aa96d51003d7f90db0))
* **ci:** create `rust.yml` ([484163f](https://github.com/taikoxyz/alethia-reth/commit/484163f1aec95e88d6e1bd39a1ab4af4c646dc91))
* **ci:** improve `docker-build` workflow ([#42](https://github.com/taikoxyz/alethia-reth/issues/42)) ([87c523b](https://github.com/taikoxyz/alethia-reth/commit/87c523b13402005b635261cf2375f4789a6e4092))
* **ci:** introduce `[profile.dev]` ([d2d0b70](https://github.com/taikoxyz/alethia-reth/commit/d2d0b70dd59f7422f1e286be46b2a91bc885ac03))
* **ci:** introduce `docker-build.yml` in workflow ([#14](https://github.com/taikoxyz/alethia-reth/issues/14)) ([05c013e](https://github.com/taikoxyz/alethia-reth/commit/05c013eed5cfb29cf0c0606af1b68c946a427cf7))
* **ci:** revert `docker-build` action updates ([#45](https://github.com/taikoxyz/alethia-reth/issues/45)) ([ab588e8](https://github.com/taikoxyz/alethia-reth/commit/ab588e80a7738511f10696db09949ae703122bd6))
* **ci:** update `.release-please-manifest.json` ([#33](https://github.com/taikoxyz/alethia-reth/issues/33)) ([c145f3f](https://github.com/taikoxyz/alethia-reth/commit/c145f3f29dd978e2fa069aeefafbb10a87edbb02))
* **ci:** update `docker-build` workflow ([4bef5df](https://github.com/taikoxyz/alethia-reth/commit/4bef5dff5114c5d803c28728da7e852a68537442))
* **ci:** update `release-please` manifest ([#32](https://github.com/taikoxyz/alethia-reth/issues/32)) ([bb1c36f](https://github.com/taikoxyz/alethia-reth/commit/bb1c36f679cb9f161bed9b9c17a98a2f4780cad7))
* **ci:** update `release-please` workflow ([#28](https://github.com/taikoxyz/alethia-reth/issues/28)) ([7f615cc](https://github.com/taikoxyz/alethia-reth/commit/7f615cc03898ae0ccd78cd49b2f204a900eb71d4))
* **ci:** update `release-please` workflow ([#30](https://github.com/taikoxyz/alethia-reth/issues/30)) ([9a80fe2](https://github.com/taikoxyz/alethia-reth/commit/9a80fe247334a4ee2a4498abfe9de1befa54989e))
* **consensus:** update checks ([480ecb6](https://github.com/taikoxyz/alethia-reth/commit/480ecb6657f9998627d4ecbef0da452c33b34515))
* **db:** add more comments for `StoredL1Origin` ([fdb2ce9](https://github.com/taikoxyz/alethia-reth/commit/fdb2ce9388a5bc839c0d6197ee9b597606149168))
* **docker:** use `nightly` as default tag ([#18](https://github.com/taikoxyz/alethia-reth/issues/18)) ([d80dc0b](https://github.com/taikoxyz/alethia-reth/commit/d80dc0b11b4f5d82c54cfc9eaf68360d44c046d0))
* **evm:** update comments in `evm` pkg ([110f248](https://github.com/taikoxyz/alethia-reth/commit/110f248bc8e8bcc57df86d7b83677d39ef8cd913))
* **factory:** remove unused code ([4fd90f7](https://github.com/taikoxyz/alethia-reth/commit/4fd90f7edba425d555fb56f98820aa7cbcb40596))
* **factory:** update comments in `factory` pkg ([f78de75](https://github.com/taikoxyz/alethia-reth/commit/f78de75f443568dc510692f68e2a60e03363a6f0))
* **main:** release 0.1.0 ([#31](https://github.com/taikoxyz/alethia-reth/issues/31)) ([9d08ff3](https://github.com/taikoxyz/alethia-reth/commit/9d08ff34254626d47d927c0e9402ca3979e0f66a))
* **main:** release 0.2.0 ([#43](https://github.com/taikoxyz/alethia-reth/issues/43)) ([e220b80](https://github.com/taikoxyz/alethia-reth/commit/e220b806d8a2ed003f1e652af813847d3ea8f50c))
* **payload:** improve payload builder ([360e32f](https://github.com/taikoxyz/alethia-reth/commit/360e32f2a2fa04ace7cc4ff47eac3d0bc7123025))
* remove an unused mod ([a4312bb](https://github.com/taikoxyz/alethia-reth/commit/a4312bba1317c05303d9b9502e77cbbb5b37c18f))
* **repo:** bump `reth` dependency to `v1.6.0` ([#16](https://github.com/taikoxyz/alethia-reth/issues/16)) ([6852971](https://github.com/taikoxyz/alethia-reth/commit/6852971cd530ec47ee0944b7c7d84cb6948cbb1f))
* **repo:** improve logging messages ([a7ef5c9](https://github.com/taikoxyz/alethia-reth/commit/a7ef5c9b4da09eb6c98e48ec3fd930ec9c99a94c))
* **repo:** introduce `clippy` rules ([#23](https://github.com/taikoxyz/alethia-reth/issues/23)) ([ec0080e](https://github.com/taikoxyz/alethia-reth/commit/ec0080e59ca5f3dd0091646d325ca127373bae48))
* **repo:** introduce `release-please` ([#26](https://github.com/taikoxyz/alethia-reth/issues/26)) ([05db995](https://github.com/taikoxyz/alethia-reth/commit/05db99557cce56ed2c860202aa1666f9c76262d3))
* **repo:** introduce `rustfmt.toml` ([#22](https://github.com/taikoxyz/alethia-reth/issues/22)) ([a3b9272](https://github.com/taikoxyz/alethia-reth/commit/a3b9272d1b8b7e81132fc814b7c6f60d57b6b0cf))
* **repo:** introduce `typos.yaml` ([#24](https://github.com/taikoxyz/alethia-reth/issues/24)) ([ccf5d88](https://github.com/taikoxyz/alethia-reth/commit/ccf5d883c8dd38bb4c708c39b3465ad86a3ebb86))
* **repo:** remove some unnecessary bounds ([721a2e7](https://github.com/taikoxyz/alethia-reth/commit/721a2e731b4e2880bb0291358a5289df87ed5387))
* **repo:** update `reth` dependencies to `v1.5.1` ([#9](https://github.com/taikoxyz/alethia-reth/issues/9)) ([c155d15](https://github.com/taikoxyz/alethia-reth/commit/c155d158e7902cb78986cc142fb5bf00987b56a6))
* **repo:** updates based on Claude Code report ([#41](https://github.com/taikoxyz/alethia-reth/issues/41)) ([b9485c1](https://github.com/taikoxyz/alethia-reth/commit/b9485c1fb80582b2b9f3125dea5a03df16832a63))
* **rpc:** fix lint warnings ([393a85c](https://github.com/taikoxyz/alethia-reth/commit/393a85c8c61ef0bc7e9b75b94990a5a4c57b2f56))
* **rpc:** improve comments in `rpc` pkg ([67564cf](https://github.com/taikoxyz/alethia-reth/commit/67564cf74cbc442b1b1f7882db0c0eb3439d643a))
* **rpc:** improve provider error handling ([545d707](https://github.com/taikoxyz/alethia-reth/commit/545d707b109474aa37c96ca577b3d76df3026749))
* **rust:** update `Cargo.toml` ([c22a490](https://github.com/taikoxyz/alethia-reth/commit/c22a490b3afaedb3f32e07af3ca90d57e0834842))
* update genesis json ([17481e8](https://github.com/taikoxyz/alethia-reth/commit/17481e83135b4022356d84f8b3ac0c74e874ca65))


### Documentation

* **db:** update comments in `db` pkg ([0ddc4d3](https://github.com/taikoxyz/alethia-reth/commit/0ddc4d31eb5fce7115df2651c9e93f8a5669c532))
* **README:** add CI badge in `README` ([#25](https://github.com/taikoxyz/alethia-reth/issues/25)) ([d246f27](https://github.com/taikoxyz/alethia-reth/commit/d246f2736f6a64ce8b7b6c845fada0a2ade84fbe))
* **repo:** create a Claude code audit report ([#40](https://github.com/taikoxyz/alethia-reth/issues/40)) ([4847949](https://github.com/taikoxyz/alethia-reth/commit/484794989daca04192dc7d9149adaee25b61eb77))
* **repo:** improve building docs ([517a04c](https://github.com/taikoxyz/alethia-reth/commit/517a04c24b1abee1629da7e199df0e66b34ed935))
* **repo:** update `README.md` ([#50](https://github.com/taikoxyz/alethia-reth/issues/50)) ([a5119bd](https://github.com/taikoxyz/alethia-reth/commit/a5119bdd4dc24edcf64faa90b4af61aa2f33345b))
* **repo:** update `README` ([f763f94](https://github.com/taikoxyz/alethia-reth/commit/f763f94f40875ea32efa6c8086aedf6e0cde0dbe))
* **repo:** update `README` ([c0a31b8](https://github.com/taikoxyz/alethia-reth/commit/c0a31b840fca20d70a01a87594083e7c8bee791c))
* **repo:** update README ([573aa97](https://github.com/taikoxyz/alethia-reth/commit/573aa9771dd2af48f06c5e1f952d14b78faef12c))
* **repo:** update README.md ([ca3fea2](https://github.com/taikoxyz/alethia-reth/commit/ca3fea209c9eabaac476c2faf1e2ec0a7deca620))
* **repo:** update some docs after repository transfer ([#1](https://github.com/taikoxyz/alethia-reth/issues/1)) ([5abaa0e](https://github.com/taikoxyz/alethia-reth/commit/5abaa0e618c837eacaa7d07e3334056c6cac2d5f))
* **repo:** update URLs in `README` ([#13](https://github.com/taikoxyz/alethia-reth/issues/13)) ([bb06ddc](https://github.com/taikoxyz/alethia-reth/commit/bb06ddc3744bbf48f6c20d5ce14bd1979054874a))
* **rpc:** add more comments in `tx_pool_content_with_min_tip` ([5ed6b33](https://github.com/taikoxyz/alethia-reth/commit/5ed6b33bb2b1421f3ad6d198bb14b447449c4533))


### Code Refactoring

* **block:** refactor `block` package ([91e00d2](https://github.com/taikoxyz/alethia-reth/commit/91e00d2143e631a45f32c134bf68e5f04a94af1f))
* **evm:** move the execution traits to `execution.rs` ([dd1f754](https://github.com/taikoxyz/alethia-reth/commit/dd1f75421f12bd69cd92e5f435436125bd10edc5))
* **rpc:** introduce `rpc/engine` package ([6835504](https://github.com/taikoxyz/alethia-reth/commit/6835504540becfc25b3aa974addd0335111f7225))


### Tests

* add debug info ([145c6ad](https://github.com/taikoxyz/alethia-reth/commit/145c6ad30304172f1aea6691e622af3fd28d1e26))
* add genesis hash test ([cd28bef](https://github.com/taikoxyz/alethia-reth/commit/cd28befb2d7b55573826ed96c37c02d2236d9be2))
* **block:** add more tests for `TaikoBlockExecutorFactory` ([#49](https://github.com/taikoxyz/alethia-reth/issues/49)) ([f7d66f0](https://github.com/taikoxyz/alethia-reth/commit/f7d66f0838bd20e18b77968bcf7310bec534f46b))
* **block:** add more unit tests ([068a027](https://github.com/taikoxyz/alethia-reth/commit/068a02766e8964fa40a6b2eab5f2d711e659731a))
* **chainspec:** add more unit tests ([1ad7b7a](https://github.com/taikoxyz/alethia-reth/commit/1ad7b7a00d0336f3b95741aac2b27e7cf1357054))
* **chainspec:** fix parser tests ([6ea1a46](https://github.com/taikoxyz/alethia-reth/commit/6ea1a4656a6829fe02c0cfd45ed779162eab662e))
* **cli:** add tests for `TaikoTables` ([763f6cd](https://github.com/taikoxyz/alethia-reth/commit/763f6cd7943459e29af92db39429bfe659a5a7fe))
* **consensus:** add more block validation unit tests ([3e445cd](https://github.com/taikoxyz/alethia-reth/commit/3e445cdde490cc7e783a00961094145166185588))
* **consensus:** fix test errors ([c6835ec](https://github.com/taikoxyz/alethia-reth/commit/c6835ec0b2088f08093f981d03e9bb8f896e36e3))
* **db:** add more tests for `StoredL1Origin` compression ([5e24160](https://github.com/taikoxyz/alethia-reth/commit/5e241608a31207a50479ceae1daa40fbac9a9e0d))
* **evm:** add more evm unit tests ([d2baede](https://github.com/taikoxyz/alethia-reth/commit/d2baedec7169b6d1afd66ebdb396eb674e5808e0))
* **evm:** fix an unit test ([#37](https://github.com/taikoxyz/alethia-reth/issues/37)) ([fda652a](https://github.com/taikoxyz/alethia-reth/commit/fda652a0eacb0578d0719fe6dabb97bc66886c38))
* **rpc:** update more tests ([bb2e735](https://github.com/taikoxyz/alethia-reth/commit/bb2e7353f228b56a67a6d273ca7a24358d2aa417))


### Workflow

* **repo:** enable `Claude Code` in workflow ([#39](https://github.com/taikoxyz/alethia-reth/issues/39)) ([d612ae5](https://github.com/taikoxyz/alethia-reth/commit/d612ae5febd3484740f1a8cbf714b71af8d2f770))

## [0.2.0](https://github.com/TatsujinLabs/taiko-reth/compare/v0.1.0...v0.2.0) (2025-08-25)


### Features

* **chainspec:** introduce `TaikoSpecId` ([#48](https://github.com/TatsujinLabs/taiko-reth/issues/48)) ([fabe734](https://github.com/TatsujinLabs/taiko-reth/commit/fabe734c01182cda6e0c0ef5ad81a08b1cd2e17d))
* **claude:** fix claude workflow and add taiko-reth-developer agent ([#46](https://github.com/TatsujinLabs/taiko-reth/issues/46)) ([b329d93](https://github.com/TatsujinLabs/taiko-reth/commit/b329d9359315ea6fae413416f31a16a4fcc5729a))
* **consensus:** improve `anchor` selector constants ([#52](https://github.com/TatsujinLabs/taiko-reth/issues/52)) ([fdbe004](https://github.com/TatsujinLabs/taiko-reth/commit/fdbe004ae6381e0c27095543cd14c49238f87a81))
* **consensus:** introduce `validate_anchor_transaction_in_block` for `TaikoBeaconConsensus` ([#47](https://github.com/TatsujinLabs/taiko-reth/issues/47)) ([c22afcb](https://github.com/TatsujinLabs/taiko-reth/commit/c22afcb12fbde4ffc69151aced0a2b8551c09b85))
* **executor:** add `execute_block` method with transaction validation for `prover` ([#58](https://github.com/TatsujinLabs/taiko-reth/issues/58)) ([ba2835f](https://github.com/TatsujinLabs/taiko-reth/commit/ba2835fd0e6f0bac37ee1430e7804843bce0991e))
* **rpc:** remove an unnecessary constant `COMPRESSION_ESTIMATION_SAFETY_COEF` ([#51](https://github.com/TatsujinLabs/taiko-reth/issues/51)) ([5e336ee](https://github.com/TatsujinLabs/taiko-reth/commit/5e336ee002817bbebb9edc428b137dd34e363514))


### Bug Fixes

* **evm:** fix a potential panic for `taiko_revm_spec` ([#54](https://github.com/TatsujinLabs/taiko-reth/issues/54)) ([5f4dba5](https://github.com/TatsujinLabs/taiko-reth/commit/5f4dba5fe67a555832f88fc03a2b4539df9fbfdc))


### Chores

* **block:** add some comments for `execute_block` ([#59](https://github.com/TatsujinLabs/taiko-reth/issues/59)) ([ad1028a](https://github.com/TatsujinLabs/taiko-reth/commit/ad1028aa5ab556878565345e8bdccbe0576b69d7))
* **ci:** build `linux/arm64` images in CI ([#44](https://github.com/TatsujinLabs/taiko-reth/issues/44)) ([e632c49](https://github.com/TatsujinLabs/taiko-reth/commit/e632c49d787fdf4f2aeae4aa96d51003d7f90db0))
* **ci:** improve `docker-build` workflow ([#42](https://github.com/TatsujinLabs/taiko-reth/issues/42)) ([87c523b](https://github.com/TatsujinLabs/taiko-reth/commit/87c523b13402005b635261cf2375f4789a6e4092))
* **ci:** revert `docker-build` action updates ([#45](https://github.com/TatsujinLabs/taiko-reth/issues/45)) ([ab588e8](https://github.com/TatsujinLabs/taiko-reth/commit/ab588e80a7738511f10696db09949ae703122bd6))
* **repo:** bump `reth` dependency to `v1.6.0` ([#16](https://github.com/TatsujinLabs/taiko-reth/issues/16)) ([6852971](https://github.com/TatsujinLabs/taiko-reth/commit/6852971cd530ec47ee0944b7c7d84cb6948cbb1f))


### Documentation

* **repo:** update `README.md` ([#50](https://github.com/TatsujinLabs/taiko-reth/issues/50)) ([a5119bd](https://github.com/TatsujinLabs/taiko-reth/commit/a5119bdd4dc24edcf64faa90b4af61aa2f33345b))


### Tests

* **block:** add more tests for `TaikoBlockExecutorFactory` ([#49](https://github.com/TatsujinLabs/taiko-reth/issues/49)) ([f7d66f0](https://github.com/TatsujinLabs/taiko-reth/commit/f7d66f0838bd20e18b77968bcf7310bec534f46b))

## [0.1.0](https://github.com/TatsujinLabs/taiko-reth/compare/v0.0.9...v0.1.0) (2025-07-27)


### Features

* add `StoredL1OriginTable` table ([c81b0a2](https://github.com/TatsujinLabs/taiko-reth/commit/c81b0a2a1ec44d98207e272801bb89fd730acfdb))
* add Auth RPCs ([e9b4dd6](https://github.com/TatsujinLabs/taiko-reth/commit/e9b4dd60979197490318eb424b1aa27f05309375))
* add tx_pool_content_with_min_tip ([79cde25](https://github.com/TatsujinLabs/taiko-reth/commit/79cde25c37d641205f7fb1188c35e27789c69404))
* **block:** use `load_cache_account` to load `TAIKO_GOLDEN_TOUCH_ADDRESS` account ([011d72f](https://github.com/TatsujinLabs/taiko-reth/commit/011d72f7aa0862a0867a2ff8d35d9a73be1bce1a))
* **chainspec:** improve chainspec pkg ([730faa9](https://github.com/TatsujinLabs/taiko-reth/commit/730faa93aab904655317e6495d99b4b6a1ef63b6))
* **chainspec:** introduce `TaikoExecutorSpec` trait ([#29](https://github.com/TatsujinLabs/taiko-reth/issues/29)) ([50d81fd](https://github.com/TatsujinLabs/taiko-reth/commit/50d81fda88fda7b15e5b6351e1f7115f522af6a1))
* **chainspec:** introduce `TaikoHardforks` trait ([fcb5e4e](https://github.com/TatsujinLabs/taiko-reth/commit/fcb5e4e89149ecb39b75014271f986ce99d67b30))
* **chainspec:** introduce Hekla testnet chainspec ([e83b5d0](https://github.com/TatsujinLabs/taiko-reth/commit/e83b5d0bec4b9b54da1eb92e012fa1a9e4fb2273))
* **cli:** improve `cli` pkg comments ([e3cf865](https://github.com/TatsujinLabs/taiko-reth/commit/e3cf8655773fe2ebcaa2df2e3ca3fd10bee1afc1))
* **consensus:** introduce `validate_against_parent_eip4936_base_fee` check ([8d50d47](https://github.com/TatsujinLabs/taiko-reth/commit/8d50d478301cb15121153bfb3c5c68c132868a75))
* **db:** improve `StoredL1Origin` `Compact` impl ([444f922](https://github.com/TatsujinLabs/taiko-reth/commit/444f9228eda60d3602afa47458a85503461dad28))
* **eth:** introduce `tx.commit` after db operation ([4683302](https://github.com/TatsujinLabs/taiko-reth/commit/4683302329337115ea47e25ead9a3e8326abc35f))
* **evm:** better `extra_execution_ctx` error handling ([ef4707c](https://github.com/TatsujinLabs/taiko-reth/commit/ef4707c3055dca0f6f56e9374c4d8606f5342759))
* **evm:** improve `Anchor` checks in handler ([#36](https://github.com/TatsujinLabs/taiko-reth/issues/36)) ([eec6204](https://github.com/TatsujinLabs/taiko-reth/commit/eec6204905c60e1e298d478a738065a1c2d44d9f))
* **evm:** improve `Anchor` transaction checks ([#35](https://github.com/TatsujinLabs/taiko-reth/issues/35)) ([89e9918](https://github.com/TatsujinLabs/taiko-reth/commit/89e9918c3151b817bdbeea33d60e1b3a5cc73016))
* **evm:** improve `Handler` ([efa9909](https://github.com/TatsujinLabs/taiko-reth/commit/efa9909e353603494c9de04f4df6dab415b10038))
* **evm:** improve `validate_against_state_and_deduct_caller` ([#19](https://github.com/TatsujinLabs/taiko-reth/issues/19)) ([9aee6fc](https://github.com/TatsujinLabs/taiko-reth/commit/9aee6fc3c262fd7e51d51e34af8f0459ff6890c1))
* **evm:** improve anchor transaction handling ([95f4403](https://github.com/TatsujinLabs/taiko-reth/commit/95f44034578a1b17194ce1403e91d35defc50379))
* **evm:** improve nonce checks in `reimburse_caller` ([#34](https://github.com/TatsujinLabs/taiko-reth/issues/34)) ([4205639](https://github.com/TatsujinLabs/taiko-reth/commit/420563922f8201228c091ab564f5bb9b909bb093))
* **evm:** introduce `extra_execution_ctx` ([31c8caa](https://github.com/TatsujinLabs/taiko-reth/commit/31c8caa38954cd7797aba4a3344ce9d45c0aaab4))
* **evm:** introduce more `inline` methods ([c8cbf3c](https://github.com/TatsujinLabs/taiko-reth/commit/c8cbf3cf44b1716928cb83712431fe2e3052f888))
* **evm:** more updates for `EvmHandler` to align the `taiko-geth` checks ([#20](https://github.com/TatsujinLabs/taiko-reth/issues/20)) ([62f6e39](https://github.com/TatsujinLabs/taiko-reth/commit/62f6e3938c2fd26e473224b8571cdc256905f7bc))
* **evm:** remove some unused code ([bbd7340](https://github.com/TatsujinLabs/taiko-reth/commit/bbd73403689d3f9c36706fcb8785bee5b96c7518))
* **factory:** decode `basefee_share_pctg` from `extra_data` ([23fd33e](https://github.com/TatsujinLabs/taiko-reth/commit/23fd33e9caa6ecc8eb00cc06dcbb07e8a0e15145))
* fix compiler error ([a68be33](https://github.com/TatsujinLabs/taiko-reth/commit/a68be33f3507813248ba79c651dcfc978607173c))
* implement `add_ons` later ([ad3bd4c](https://github.com/TatsujinLabs/taiko-reth/commit/ad3bd4cf3e11dbc5c264b485406c6b0b7b5df447))
* implement `PayloadBuilder` ([6f469c2](https://github.com/TatsujinLabs/taiko-reth/commit/6f469c23d517b9413ad22611986ad22836043796))
* implement `PayloadBuilderAttributes` ([c4ab8c0](https://github.com/TatsujinLabs/taiko-reth/commit/c4ab8c0c926dd266f485ac8a040198fb334b8c80))
* implement `taiko_payload` ([507161b](https://github.com/TatsujinLabs/taiko-reth/commit/507161befbdd32b1ee521c40aa007acc8a4b44e0))
* implement DebugNode for TaikoNode ([a16fb96](https://github.com/TatsujinLabs/taiko-reth/commit/a16fb9601f29fd31485648a498ea09521502257f))
* implement TaikoAddOns ([52600b1](https://github.com/TatsujinLabs/taiko-reth/commit/52600b1cbdddf378f9842e14e7a53a7741f97e9a))
* improve block assembler ([8e7049a](https://github.com/TatsujinLabs/taiko-reth/commit/8e7049a032b1a676035a696966b7e3e06eb6c12c))
* improve engine API ([6045379](https://github.com/TatsujinLabs/taiko-reth/commit/6045379564e6b38479811962ca9197af5823d165))
* improve TaikoPayloadBuilder ([3d900d1](https://github.com/TatsujinLabs/taiko-reth/commit/3d900d1c3766436b65a494f7a04f64b3efecae25))
* initial commit ([70f7ebb](https://github.com/TatsujinLabs/taiko-reth/commit/70f7ebbff5761d96136d816b32e64f56904a3a88))
* introduce `chainspec` ([6c40ccc](https://github.com/TatsujinLabs/taiko-reth/commit/6c40ccce0cdff98998bb0ca2042c1095b83b1ad1))
* introduce `cli` package ([ebae161](https://github.com/TatsujinLabs/taiko-reth/commit/ebae16187355d108cf58ee4249ba8e9ddf23dbcb))
* introduce `cli` package ([70bd39d](https://github.com/TatsujinLabs/taiko-reth/commit/70bd39d74d46fa64ba0c719ca404c7befa8d116c))
* introduce `COMPRESSION_ESTIMATION_SAFTY_COEF` ([95da36c](https://github.com/TatsujinLabs/taiko-reth/commit/95da36cd67f5ac4b3938b47ff12dec22a7eebd74))
* introduce `TaikoApiError::GethNotFound ` ([52168f4](https://github.com/TatsujinLabs/taiko-reth/commit/52168f4638f8dbdf4ff92dc4b3885b2a98be5464))
* introduce `TaikoBlockExecutor` ([694d0d1](https://github.com/TatsujinLabs/taiko-reth/commit/694d0d1f5bc43e89f6e7c4fb43c8b41925e6f536))
* introduce `TaikoChainSpec` ([34ec64e](https://github.com/TatsujinLabs/taiko-reth/commit/34ec64eba0bf397b555bb967f3cf33a09bca3831))
* introduce `TaikoChainSpecParser` ([5762ee6](https://github.com/TatsujinLabs/taiko-reth/commit/5762ee6533780ae57a14c1318d91102214cad728))
* introduce `TaikoConsensusBuilder` ([b4fc3aa](https://github.com/TatsujinLabs/taiko-reth/commit/b4fc3aab1e7e444df200fd81bee2fc94006e85df))
* introduce `TaikoEngineApiBuilder` ([fd8042c](https://github.com/TatsujinLabs/taiko-reth/commit/fd8042cd910239c3b127fde188822798ebda2354))
* introduce `TaikoEthApi` ([f9ba4e2](https://github.com/TatsujinLabs/taiko-reth/commit/f9ba4e2f31ba12467ba887f501a97520a2892b14))
* introduce `TaikoExecutionData` ([1706435](https://github.com/TatsujinLabs/taiko-reth/commit/1706435281d1219c2d61a300430510595b19bdb3))
* introduce `TaikoNextBlockEnvAttributes` ([9059378](https://github.com/TatsujinLabs/taiko-reth/commit/905937838f3d4d38e0ef698b2d7c23278033dff4))
* introduce consensus validation ([c1e4f72](https://github.com/TatsujinLabs/taiko-reth/commit/c1e4f7294617abe50daffc8ec26ed78623da0d22))
* introduce devnet json ([23cbd80](https://github.com/TatsujinLabs/taiko-reth/commit/23cbd8004a86c40b70e3cd019a711dd9e6fac973))
* introduce TaikoChainSpec ([d04ad7d](https://github.com/TatsujinLabs/taiko-reth/commit/d04ad7d6997bc1054e3cba8c9b84e152bca090b8))
* introduce TaikoExtApi ([0ac9836](https://github.com/TatsujinLabs/taiko-reth/commit/0ac983690fab09808605d997d651e803cf3459cb))
* **payload:** compatibility changes for `TaikoExecutionData` ([ba3ea3d](https://github.com/TatsujinLabs/taiko-reth/commit/ba3ea3d462ffb76e4cfa7e344787d75f7ea6178c))
* **payload:** improve `withdrawals` checks ([dabec5e](https://github.com/TatsujinLabs/taiko-reth/commit/dabec5e7c2a584b453037507d6873b5c5aa30ca6))
* **payload:** use `alloy_primitives::Bytes` ([6a11c4a](https://github.com/TatsujinLabs/taiko-reth/commit/6a11c4a91376bb409fe898cbdb68790ebd56411e))
* remove an unused file ([2554523](https://github.com/TatsujinLabs/taiko-reth/commit/25545238d032f7bdad9440980cb24924f9cfedf8))
* **repo:** improve error handling ([bcb6a0b](https://github.com/TatsujinLabs/taiko-reth/commit/bcb6a0b76ea996cd7891f1cae195e8e3169e88b6))
* **rpc:** implement `txPoolContentWithMinTip` API ([c6e83ef](https://github.com/TatsujinLabs/taiko-reth/commit/c6e83efbf46e1c1b8d3902cb8dd4d95c012b8651))
* **rpc:** improve `TaikoEngineApi` APIs ([d527ff9](https://github.com/TatsujinLabs/taiko-reth/commit/d527ff9f9b7b684ec902e6f39b44e7509a4c81ea))
* **rpc:** improve block hash fetching ([b2ecf0d](https://github.com/TatsujinLabs/taiko-reth/commit/b2ecf0de1a135b64a31f471e5b5fc8108254a97f))
* **rpc:** improve state provider error handling ([4b30a6b](https://github.com/TatsujinLabs/taiko-reth/commit/4b30a6b39972e1c5c4bfd794e20809facd152053))
* **rpc:** introduce `taikoAuth_setL1OriginSignature` RPC ([e7c163a](https://github.com/TatsujinLabs/taiko-reth/commit/e7c163a04d7938c99f6e159f8a914bbca07e56a1))
* **rpc:** rename `L1Origin` to `RpcL1Origin` ([f6194c1](https://github.com/TatsujinLabs/taiko-reth/commit/f6194c164b48cef64c967c4057f9ed3eb194bf03))
* **rpc:** use `GethNotFound` when no item found in database ([8a08ed2](https://github.com/TatsujinLabs/taiko-reth/commit/8a08ed2fa8a6691fe7798991120ecd102448dc7b))
* two more impls ([75e9d8c](https://github.com/TatsujinLabs/taiko-reth/commit/75e9d8c834e1c5ae163327d43b809a6fcb49343d))
* update `build_evm` ([e120516](https://github.com/TatsujinLabs/taiko-reth/commit/e120516763fb786a7219196a35d700680e3ec5f6))
* update `TaikoEngineApi` ([8b40007](https://github.com/TatsujinLabs/taiko-reth/commit/8b400076fbef3202d5cfb34cab2c43b7ad5c677f))
* update `TaikoEngineValidator` ([c7602e0](https://github.com/TatsujinLabs/taiko-reth/commit/c7602e060644eaa6b2976c624e7a4e78fbf6837b))
* update evm creation ([b45c339](https://github.com/TatsujinLabs/taiko-reth/commit/b45c33904910a75010e8d9710a5cd8cdfc116edb))
* update execution ([8ddcaec](https://github.com/TatsujinLabs/taiko-reth/commit/8ddcaec83139b50981529bded6ec5ad76aca4456))
* update factory ([8e69190](https://github.com/TatsujinLabs/taiko-reth/commit/8e691907457563c0bb2e5f3ab43b750ab0321f7e))
* update fork_choice_updated_v2 ([8a07146](https://github.com/TatsujinLabs/taiko-reth/commit/8a07146ed7477999a079a6ffdc058c6667989931))
* update l1Origin APIs ([5be6c89](https://github.com/TatsujinLabs/taiko-reth/commit/5be6c890d0515f5f1fe1b02348f6777d4bd930a3))
* update lib.rs ([7f827ba](https://github.com/TatsujinLabs/taiko-reth/commit/7f827ba009a1b00b2697f639a742def31a4c0e3e))
* update namespace ([7d78977](https://github.com/TatsujinLabs/taiko-reth/commit/7d78977b208dc097a6083774fed697519a99d347))
* update payload ([f075fb5](https://github.com/TatsujinLabs/taiko-reth/commit/f075fb5e530cd9d5a4950b8a60a49dbeb751d060))
* update payload id ([b33b05b](https://github.com/TatsujinLabs/taiko-reth/commit/b33b05b7408a89abcd6da3d2ac49fbff2e3a407b))
* update payload input ([fa40bc2](https://github.com/TatsujinLabs/taiko-reth/commit/fa40bc2b6cb728ed6572be5d3d377be95a0a34e4))
* update Provider ([107b1b1](https://github.com/TatsujinLabs/taiko-reth/commit/107b1b1f7a924f4896a069d2bad0960997299fee))
* update TaikoAddOns ([a657e13](https://github.com/TatsujinLabs/taiko-reth/commit/a657e13277f097a48649683e2020f47e690815a7))
* use `BuildOutcome::Freeze` for payload builder ([ef116f6](https://github.com/TatsujinLabs/taiko-reth/commit/ef116f65699e79a2f2316fd7380f948ad578117a))
* use `TaikoEngineApiServer` trait ([f4aec97](https://github.com/TatsujinLabs/taiko-reth/commit/f4aec97c659bff26ffb17928776776ae59a85ae6))
* use `TaikoPayloadBuilderBuilder` ([4234a29](https://github.com/TatsujinLabs/taiko-reth/commit/4234a29f2887377768a03c89a24e2c1a8370f7e6))


### Bug Fixes

* **evm:** fix `reimburse_caller` implementation in EVM handler ([#17](https://github.com/TatsujinLabs/taiko-reth/issues/17)) ([238b4d9](https://github.com/TatsujinLabs/taiko-reth/commit/238b4d9cc4211c6eb0a926b99700d515df002c18))
* **evm:** fix basefee sharing ([eba256a](https://github.com/TatsujinLabs/taiko-reth/commit/eba256a48a2e650c8170a5390622fe64ba8a5bc0))
* **evm:** touch `treasury_account` in `reward_beneficiary` ([2e51bce](https://github.com/TatsujinLabs/taiko-reth/commit/2e51bce7074e0d197500ad18555593b75b963be3))
* **factory:** fix `golden_touch_address_initialial_nonce` before execution ([33ddd2d](https://github.com/TatsujinLabs/taiko-reth/commit/33ddd2d359f2bedc8b46d7d45cb95f707ecd1ba0))
* fix `evm_env` ([e085cb6](https://github.com/TatsujinLabs/taiko-reth/commit/e085cb601cff99a71aba50b0cb7bbaf61a0ba39a))
* fix hex decoding ([9f7d804](https://github.com/TatsujinLabs/taiko-reth/commit/9f7d80464e2cde3d1bee9474e463ec8927455435))
* fix mainnet genesis JSON ([101fb28](https://github.com/TatsujinLabs/taiko-reth/commit/101fb284d0244455bd1979e6c9b0fdcc598f1d6a))
* fix RPC return types ([473cd19](https://github.com/TatsujinLabs/taiko-reth/commit/473cd199f6ea06459a2d64f936a56a4bbc9a32d5))
* **repo:** fix a typo in `Cargo.toml` ([#15](https://github.com/TatsujinLabs/taiko-reth/issues/15)) ([b70eda7](https://github.com/TatsujinLabs/taiko-reth/commit/b70eda70de15d74e333d9c8d36641025138596c3))
* **rpc:** fix state provider database in `tx_pool_content_with_min_tip` RPC ([d588a65](https://github.com/TatsujinLabs/taiko-reth/commit/d588a65c341cbf821f7c88beb08b262d5c129027))
* **rpc:** improve `set_head_l1_origin` return type ([152d020](https://github.com/TatsujinLabs/taiko-reth/commit/152d02086efefd4e3918fcc04ac98742a17cdd06))


### Chores

* **bin:** update comments in `main.rs` ([689e68a](https://github.com/TatsujinLabs/taiko-reth/commit/689e68a5607fb798400f29c4e761f86c463f3eee))
* **ci:** add `Dockerfile` ([4227b25](https://github.com/TatsujinLabs/taiko-reth/commit/4227b258bed79bbbb2c9b4022a4c921cd493b499))
* **ci:** create `rust.yml` ([484163f](https://github.com/TatsujinLabs/taiko-reth/commit/484163f1aec95e88d6e1bd39a1ab4af4c646dc91))
* **ci:** introduce `[profile.dev]` ([d2d0b70](https://github.com/TatsujinLabs/taiko-reth/commit/d2d0b70dd59f7422f1e286be46b2a91bc885ac03))
* **ci:** introduce `docker-build.yml` in workflow ([#14](https://github.com/TatsujinLabs/taiko-reth/issues/14)) ([05c013e](https://github.com/TatsujinLabs/taiko-reth/commit/05c013eed5cfb29cf0c0606af1b68c946a427cf7))
* **ci:** update `.release-please-manifest.json` ([#33](https://github.com/TatsujinLabs/taiko-reth/issues/33)) ([c145f3f](https://github.com/TatsujinLabs/taiko-reth/commit/c145f3f29dd978e2fa069aeefafbb10a87edbb02))
* **ci:** update `docker-build` workflow ([4bef5df](https://github.com/TatsujinLabs/taiko-reth/commit/4bef5dff5114c5d803c28728da7e852a68537442))
* **ci:** update `release-please` manifest ([#32](https://github.com/TatsujinLabs/taiko-reth/issues/32)) ([bb1c36f](https://github.com/TatsujinLabs/taiko-reth/commit/bb1c36f679cb9f161bed9b9c17a98a2f4780cad7))
* **ci:** update `release-please` workflow ([#28](https://github.com/TatsujinLabs/taiko-reth/issues/28)) ([7f615cc](https://github.com/TatsujinLabs/taiko-reth/commit/7f615cc03898ae0ccd78cd49b2f204a900eb71d4))
* **ci:** update `release-please` workflow ([#30](https://github.com/TatsujinLabs/taiko-reth/issues/30)) ([9a80fe2](https://github.com/TatsujinLabs/taiko-reth/commit/9a80fe247334a4ee2a4498abfe9de1befa54989e))
* **consensus:** update checks ([480ecb6](https://github.com/TatsujinLabs/taiko-reth/commit/480ecb6657f9998627d4ecbef0da452c33b34515))
* **db:** add more comments for `StoredL1Origin` ([fdb2ce9](https://github.com/TatsujinLabs/taiko-reth/commit/fdb2ce9388a5bc839c0d6197ee9b597606149168))
* **docker:** use `nightly` as default tag ([#18](https://github.com/TatsujinLabs/taiko-reth/issues/18)) ([d80dc0b](https://github.com/TatsujinLabs/taiko-reth/commit/d80dc0b11b4f5d82c54cfc9eaf68360d44c046d0))
* **evm:** update comments in `evm` pkg ([110f248](https://github.com/TatsujinLabs/taiko-reth/commit/110f248bc8e8bcc57df86d7b83677d39ef8cd913))
* **factory:** remove unused code ([4fd90f7](https://github.com/TatsujinLabs/taiko-reth/commit/4fd90f7edba425d555fb56f98820aa7cbcb40596))
* **factory:** update comments in `factory` pkg ([f78de75](https://github.com/TatsujinLabs/taiko-reth/commit/f78de75f443568dc510692f68e2a60e03363a6f0))
* **payload:** improve payload builder ([360e32f](https://github.com/TatsujinLabs/taiko-reth/commit/360e32f2a2fa04ace7cc4ff47eac3d0bc7123025))
* remove an unused mod ([a4312bb](https://github.com/TatsujinLabs/taiko-reth/commit/a4312bba1317c05303d9b9502e77cbbb5b37c18f))
* **repo:** improve logging messages ([a7ef5c9](https://github.com/TatsujinLabs/taiko-reth/commit/a7ef5c9b4da09eb6c98e48ec3fd930ec9c99a94c))
* **repo:** introduce `clippy` rules ([#23](https://github.com/TatsujinLabs/taiko-reth/issues/23)) ([ec0080e](https://github.com/TatsujinLabs/taiko-reth/commit/ec0080e59ca5f3dd0091646d325ca127373bae48))
* **repo:** introduce `release-please` ([#26](https://github.com/TatsujinLabs/taiko-reth/issues/26)) ([05db995](https://github.com/TatsujinLabs/taiko-reth/commit/05db99557cce56ed2c860202aa1666f9c76262d3))
* **repo:** introduce `rustfmt.toml` ([#22](https://github.com/TatsujinLabs/taiko-reth/issues/22)) ([a3b9272](https://github.com/TatsujinLabs/taiko-reth/commit/a3b9272d1b8b7e81132fc814b7c6f60d57b6b0cf))
* **repo:** introduce `typos.yaml` ([#24](https://github.com/TatsujinLabs/taiko-reth/issues/24)) ([ccf5d88](https://github.com/TatsujinLabs/taiko-reth/commit/ccf5d883c8dd38bb4c708c39b3465ad86a3ebb86))
* **repo:** remove some unnecessary bounds ([721a2e7](https://github.com/TatsujinLabs/taiko-reth/commit/721a2e731b4e2880bb0291358a5289df87ed5387))
* **repo:** update `reth` dependencies to `v1.5.1` ([#9](https://github.com/TatsujinLabs/taiko-reth/issues/9)) ([c155d15](https://github.com/TatsujinLabs/taiko-reth/commit/c155d158e7902cb78986cc142fb5bf00987b56a6))
* **repo:** updates based on Claude Code report ([#41](https://github.com/TatsujinLabs/taiko-reth/issues/41)) ([b9485c1](https://github.com/TatsujinLabs/taiko-reth/commit/b9485c1fb80582b2b9f3125dea5a03df16832a63))
* **rpc:** fix lint warnings ([393a85c](https://github.com/TatsujinLabs/taiko-reth/commit/393a85c8c61ef0bc7e9b75b94990a5a4c57b2f56))
* **rpc:** improve comments in `rpc` pkg ([67564cf](https://github.com/TatsujinLabs/taiko-reth/commit/67564cf74cbc442b1b1f7882db0c0eb3439d643a))
* **rpc:** improve provider error handling ([545d707](https://github.com/TatsujinLabs/taiko-reth/commit/545d707b109474aa37c96ca577b3d76df3026749))
* **rust:** update `Cargo.toml` ([c22a490](https://github.com/TatsujinLabs/taiko-reth/commit/c22a490b3afaedb3f32e07af3ca90d57e0834842))
* update genesis json ([17481e8](https://github.com/TatsujinLabs/taiko-reth/commit/17481e83135b4022356d84f8b3ac0c74e874ca65))


### Documentation

* **db:** update comments in `db` pkg ([0ddc4d3](https://github.com/TatsujinLabs/taiko-reth/commit/0ddc4d31eb5fce7115df2651c9e93f8a5669c532))
* **README:** add CI badge in `README` ([#25](https://github.com/TatsujinLabs/taiko-reth/issues/25)) ([d246f27](https://github.com/TatsujinLabs/taiko-reth/commit/d246f2736f6a64ce8b7b6c845fada0a2ade84fbe))
* **repo:** improve building docs ([517a04c](https://github.com/TatsujinLabs/taiko-reth/commit/517a04c24b1abee1629da7e199df0e66b34ed935))
* **repo:** update `README` ([f763f94](https://github.com/TatsujinLabs/taiko-reth/commit/f763f94f40875ea32efa6c8086aedf6e0cde0dbe))
* **repo:** update `README` ([c0a31b8](https://github.com/TatsujinLabs/taiko-reth/commit/c0a31b840fca20d70a01a87594083e7c8bee791c))
* **repo:** update README ([573aa97](https://github.com/TatsujinLabs/taiko-reth/commit/573aa9771dd2af48f06c5e1f952d14b78faef12c))
* **repo:** update README.md ([ca3fea2](https://github.com/TatsujinLabs/taiko-reth/commit/ca3fea209c9eabaac476c2faf1e2ec0a7deca620))
* **repo:** update URLs in `README` ([#13](https://github.com/TatsujinLabs/taiko-reth/issues/13)) ([bb06ddc](https://github.com/TatsujinLabs/taiko-reth/commit/bb06ddc3744bbf48f6c20d5ce14bd1979054874a))
* **rpc:** add more comments in `tx_pool_content_with_min_tip` ([5ed6b33](https://github.com/TatsujinLabs/taiko-reth/commit/5ed6b33bb2b1421f3ad6d198bb14b447449c4533))


### Code Refactoring

* **block:** refactor `block` package ([91e00d2](https://github.com/TatsujinLabs/taiko-reth/commit/91e00d2143e631a45f32c134bf68e5f04a94af1f))
* **evm:** move the execution traits to `execution.rs` ([dd1f754](https://github.com/TatsujinLabs/taiko-reth/commit/dd1f75421f12bd69cd92e5f435436125bd10edc5))
* **rpc:** introduce `rpc/engine` package ([6835504](https://github.com/TatsujinLabs/taiko-reth/commit/6835504540becfc25b3aa974addd0335111f7225))


### Tests

* add debug info ([145c6ad](https://github.com/TatsujinLabs/taiko-reth/commit/145c6ad30304172f1aea6691e622af3fd28d1e26))
* add genesis hash test ([cd28bef](https://github.com/TatsujinLabs/taiko-reth/commit/cd28befb2d7b55573826ed96c37c02d2236d9be2))
* **block:** add more unit tests ([068a027](https://github.com/TatsujinLabs/taiko-reth/commit/068a02766e8964fa40a6b2eab5f2d711e659731a))
* **chainspec:** add more unit tests ([1ad7b7a](https://github.com/TatsujinLabs/taiko-reth/commit/1ad7b7a00d0336f3b95741aac2b27e7cf1357054))
* **chainspec:** fix parser tests ([6ea1a46](https://github.com/TatsujinLabs/taiko-reth/commit/6ea1a4656a6829fe02c0cfd45ed779162eab662e))
* **cli:** add tests for `TaikoTables` ([763f6cd](https://github.com/TatsujinLabs/taiko-reth/commit/763f6cd7943459e29af92db39429bfe659a5a7fe))
* **consensus:** add more block validation unit tests ([3e445cd](https://github.com/TatsujinLabs/taiko-reth/commit/3e445cdde490cc7e783a00961094145166185588))
* **consensus:** fix test errors ([c6835ec](https://github.com/TatsujinLabs/taiko-reth/commit/c6835ec0b2088f08093f981d03e9bb8f896e36e3))
* **db:** add more tests for `StoredL1Origin` compression ([5e24160](https://github.com/TatsujinLabs/taiko-reth/commit/5e241608a31207a50479ceae1daa40fbac9a9e0d))
* **evm:** add more evm unit tests ([d2baede](https://github.com/TatsujinLabs/taiko-reth/commit/d2baedec7169b6d1afd66ebdb396eb674e5808e0))
* **evm:** fix an unit test ([#37](https://github.com/TatsujinLabs/taiko-reth/issues/37)) ([fda652a](https://github.com/TatsujinLabs/taiko-reth/commit/fda652a0eacb0578d0719fe6dabb97bc66886c38))
* **rpc:** update more tests ([bb2e735](https://github.com/TatsujinLabs/taiko-reth/commit/bb2e7353f228b56a67a6d273ca7a24358d2aa417))


### Workflow

* **repo:** enable `Claude Code` in workflow ([#39](https://github.com/TatsujinLabs/taiko-reth/issues/39)) ([d612ae5](https://github.com/TatsujinLabs/taiko-reth/commit/d612ae5febd3484740f1a8cbf714b71af8d2f770))
