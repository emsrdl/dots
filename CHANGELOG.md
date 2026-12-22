# Changelog

## [0.11.3](https://github.com/emsrdl/dots/compare/v0.11.2...v0.11.3) (2026-12-22)


### Bug Fixes

* redraw progress spinner atomically ([#52](https://github.com/emsrdl/dots/issues/52)) ([f8e9413](https://github.com/emsrdl/dots/commit/f8e9413a8d818221152fe3a30ce32870bcb7fb8e))

## [0.11.2](https://github.com/emsrdl/dots/compare/v0.11.1...v0.11.2) (2026-12-17)


### Bug Fixes

* the diff opens in the pager and leaves the screen clean ([#50](https://github.com/emsrdl/dots/issues/50)) ([ad56522](https://github.com/emsrdl/dots/commit/ad56522d9fdd8be089ecde4a942635f90d0aaa2a))

## [0.11.1](https://github.com/emsrdl/dots/compare/v0.11.0...v0.11.1) (2026-12-17)


### Bug Fixes

* the diff closes with the pager instead of staying on screen ([#48](https://github.com/emsrdl/dots/issues/48)) ([9f9614d](https://github.com/emsrdl/dots/commit/9f9614dddfdd6a72359f1bc195db9eaa37e3cfb4))

## [0.11.0](https://github.com/emsrdl/dots/compare/v0.10.0...v0.11.0) (2026-12-17)


### ⚠ BREAKING CHANGES

* `when = { os = "windows" }` (or "win") is now an error; remove it from `dots.toml`.

### Bug Fixes

* reject os = "windows" in dots.toml ([#46](https://github.com/emsrdl/dots/issues/46)) ([dfcd978](https://github.com/emsrdl/dots/commit/dfcd978bdbff9dd03b834be9dee328ec60d97c83))

## [0.10.0](https://github.com/emsrdl/dots/compare/v0.9.0...v0.10.0) (2026-12-17)


### Features

* dots check shows one block per profile in narrow terminals ([#42](https://github.com/emsrdl/dots/issues/42)) ([4b27d30](https://github.com/emsrdl/dots/commit/4b27d30b32ab79ebc8efb8a779c586b64a794332))
* dots remove, and one question before commit and push ([#44](https://github.com/emsrdl/dots/issues/44)) ([0b60733](https://github.com/emsrdl/dots/commit/0b60733abe2f4a66123bb8eda0a52ff590e558c6))

## [0.9.0](https://github.com/emsrdl/dots/compare/v0.8.0...v0.9.0) (2026-12-14)


### Features

* tidy list layout in check and status; no panic on a closed pipe ([#40](https://github.com/emsrdl/dots/issues/40)) ([358e0b1](https://github.com/emsrdl/dots/commit/358e0b16c08e2515369015427e5451a6384e265f))

## [0.8.0](https://github.com/emsrdl/dots/compare/v0.7.0...v0.8.0) (2026-12-14)


### Features

* animated progress for slow steps ([#38](https://github.com/emsrdl/dots/issues/38)) ([331322e](https://github.com/emsrdl/dots/commit/331322ed7f4546883db499b18aa765573e96d08d))

## [0.7.0](https://github.com/emsrdl/dots/compare/v0.6.0...v0.7.0) (2026-12-12)


### ⚠ BREAKING CHANGES

* `modules/` → `configs/`, profile key `modules` → `configs`, `[modules.x]` / `[installs.x]` → `[packages.x]`, setup scripts listed under profile `setup`; `dots add config -m` → `dots add --to`, `dots add module|setup` → `dots new configs|setup`.

### Features

* split configs, packages and setup; dots add --to and dots new ([#36](https://github.com/emsrdl/dots/issues/36)) ([93061e6](https://github.com/emsrdl/dots/commit/93061e6c994280578471b541bce667aae8f1f44a))


### Bug Fixes

* column heads in dots check instead of a legend row ([#34](https://github.com/emsrdl/dots/issues/34)) ([e253f51](https://github.com/emsrdl/dots/commit/e253f5157067fa8f0382624ba9e0a000db5ba298))

## [0.6.0](https://github.com/emsrdl/dots/compare/v0.5.1...v0.6.0) (2026-12-10)

### Features

- single-key prompts with diff option before push ([#31](https://github.com/emsrdl/dots/issues/31)) ([fffa6b9](https://github.com/emsrdl/dots/commit/fffa6b9fc4444d24dd4e28b710245172c78ba990))

## [0.5.1](https://github.com/emsrdl/dots/compare/v0.5.0...v0.5.1) (2026-12-10)

### Bug Fixes

- keep --help compact; value descriptions only in completions ([#29](https://github.com/emsrdl/dots/issues/29)) ([9e0f743](https://github.com/emsrdl/dots/commit/9e0f7434c8656f29080472454940ba7670613e6a))

## [0.5.0](https://github.com/emsrdl/dots/compare/v0.4.0...v0.5.0) (2026-12-10)

### Features

- shell completions for fish, zsh and bash ([#27](https://github.com/emsrdl/dots/issues/27)) ([14c247c](https://github.com/emsrdl/dots/commit/14c247c9f6d21d7c268e3a5f99aa47cd314fb0cf))

### Bug Fixes

- dots init only takes folders that mirror $HOME for modules ([#26](https://github.com/emsrdl/dots/issues/26)) ([46804b4](https://github.com/emsrdl/dots/commit/46804b4c54851d509a7df4b7b3f3af44393148d7))

## [0.4.0](https://github.com/emsrdl/dots/compare/v0.3.0...v0.4.0) (2026-12-10)

### Features

- dots check and warnings for unused or missing modules ([#19](https://github.com/emsrdl/dots/issues/19)) ([0702716](https://github.com/emsrdl/dots/commit/0702716af796352d3b09a6510dff4661b3d4d02b))

## [0.3.0](https://github.com/emsrdl/dots/compare/v0.2.0...v0.3.0) (2026-12-10)

### Features

- install.sh, dots self-update and update hint in status ([#17](https://github.com/emsrdl/dots/issues/17)) ([d977dac](https://github.com/emsrdl/dots/commit/d977dacb87476dbc978d2d8032c52b9725531da2))

### Bug Fixes

- profiles typed at dots init add to the suggestions ([#16](https://github.com/emsrdl/dots/issues/16)) ([9631d6c](https://github.com/emsrdl/dots/commit/9631d6ccebaaa99fd8607f0ca6541b2a01acb237))

## [0.2.0](https://github.com/emsrdl/dots/compare/v0.1.2...v0.2.0) (2026-12-10)

### Features

- JSON schema for dots.toml ([#14](https://github.com/emsrdl/dots/issues/14)) ([ec4efae](https://github.com/emsrdl/dots/commit/ec4efae376fd1d50297bc5647dfe44a66db1e7c8))
- minimal, consistent output for every command ([#13](https://github.com/emsrdl/dots/issues/13)) ([2171d8b](https://github.com/emsrdl/dots/commit/2171d8b5be64e212eab7cc9cd63506bda37f3f7e))

## [0.1.2](https://github.com/emsrdl/dots/compare/v0.1.1...v0.1.2) (2026-12-09)

### Bug Fixes

- bump the crates group across 1 directory with 3 updates ([#3](https://github.com/emsrdl/dots/issues/3)) ([dfe9c57](https://github.com/emsrdl/dots/commit/dfe9c573848efee0c5f9bb783b616fa5f2bb20b2))

## [0.1.1](https://github.com/emsrdl/dots/compare/v0.1.0...v0.1.1) (2026-12-09)

### Bug Fixes

- publish releases only after their binaries are attached ([#7](https://github.com/emsrdl/dots/issues/7)) ([253b72c](https://github.com/emsrdl/dots/commit/253b72c4d2b00dacbc04f1f335e2574c8107ed0e))

## 0.1.0 (2026-12-09)

### Features

- automated releases with Homebrew tap, warn about orphan setup scripts ([#1](https://github.com/emsrdl/dots/issues/1)) ([7982c12](https://github.com/emsrdl/dots/commit/7982c123191d8e93166192bf2aebe8dd53c3f557))
