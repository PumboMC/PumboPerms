# Changelog

All notable changes to PumboPerms, one section per release. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

## [2.0.1] - 2026-12-24

### Added

- On Pumpkin, Tab completes the permissions of every loaded plugin.

### Changed

- On Pumpkin, `*` automatically covers the permissions of every loaded plugin.
- With `limits.argument-permissions: true`, Tab in `permission set` and `unset` offers only the permissions the sender may change.

### Fixed

- Permissions of plugins with capital letters in their name, such as `MyPlugin:use`, work on Pumpkin.

## [2.0.0] - 2026-12-17

### Changed

- Runs on Pumpkin 0.3.0 (Minecraft 26.4); files for older Pumpkin releases stay in 1.1.0 and earlier.
- Tab completes player, group, track and node names again, on newer Pumpkin releases too.
- A staff limit switch written as `on` or `yes` in `config.yml` turns the limit on; before, it was left off with a warning.

## [1.1.0] - 2026-11-22

### Added

- Staff limits: `limits.argument-permissions` and `limits.require-group-membership`, both off by default.
- Placeholders through PumpkinPIE.
- `%pumboperms_weight%` and the field `weight` in the `info` answer to other plugins: the weight of the player's rank.
- Pumpkin 0.2.2, with the file for 0.2.1.

### Changed

- Players with their own groups, permissions or meta stay in the database while offline.
- A change no longer copies all data.
- `/pp export` no longer needs memory for the whole database.
- `group info` and `listmembers` count only memberships that have not ended.

## [1.0.2] - 2026-11-11

### Fixed

- Pumpkin 0.2.2 crashing when a player types an argument of `/pp` (on 0.2.2 Tab no longer completes player and group names).

## [1.0.1] - 2026-10-30

### Added

- Own file for Pumpkin 0.2.0: `PumboPerms-Pumpkin-0.2.0-1.0.1.wasm`.

### Changed

- The 26.3 file is built for Pumpkin 0.2.1 and no longer loads on 0.2.0.

## [1.0.0] - 2026-10-16

First stable release. Run `/pp export` before you upgrade from 0.1.2-beta: 1.0.0 upgrades the database, and 0.1.2-beta cannot open it again.

### Added

- Tab completion for `/pp`.
- Command aliases and switching subcommands off.
- Pages in long lists.
- Command list for `/pp user`, `/pp group` and `/pp track`.
- New config and language options added on update.

### Changed

- New chat formatting.
- Tab shows only what you may use (on Pumpkin 0.1.0-dev it still lists every command).
- Players without a group are in `default` everywhere.
- `group.<name>` checks group membership.
- `defaults.op-level` covers only `/pp`.
- Imports keep your own changes when run again.
- Imports skip broken entries instead of stopping.
- `/pp reload` applies all settings.
- `provider.refresh-seconds` defaults to 5.
- Faster rank changes.
- Lower memory use with many players.
- `/pp log` reads one page at a time.

### Removed

- `/pp editor` from the help and Tab.

### Fixed

- Temporary ranks ending late.
- Removing a temporary entry also removing the permanent one.
- Permissions after a cancelled world change.
- Removed ranks coming back on join.
- Broken `config.yml` resetting settings.
- `/pp export` overwriting files.
- Unreadable database not tried again.
- Incomplete commands showing an unknown command.
- Damaged name records blocking the database.
- Group changes not reaching players through `default`.
- Two copies writing to one database.
- English text in Polish messages.

### Security

- `/pp import <file>` only from the console.
- Command blocks, signs and functions can no longer run `/pp` as the console.
- No ranks for players an import names only by nickname.
- `/tp`, `/xp`, `/banip` and `/pardonip` checked after `/execute`.
- UUIDs next to player names in replies.
- Control characters and too long texts refused.

## [0.1.2-beta] - 2026-10-09

### Added

- Placeholders for other plugins: `%pumboperms_prefix%`, `_suffix`, `_rank`, `_group`, `_groups` and `%pumboperms_meta:<key>%`, on Pumpkin and on PumboProx. See [INTEGRATION.md](INTEGRATION.md).

## [0.1.1-beta] - 2026-10-09

No changes in PumboPerms; built with the shared library of 0.1.1-beta.

## [0.1.0-beta.1] - 2026-10-09

First public beta.

[Unreleased]: https://github.com/PumboMC/PumboPerms/compare/v2.0.1...HEAD
[2.0.1]: https://github.com/PumboMC/PumboPerms/compare/v2.0.0...v2.0.1
[2.0.0]: https://github.com/PumboMC/PumboPerms/compare/v1.1.0...v2.0.0
[1.1.0]: https://github.com/PumboMC/PumboPerms/compare/v1.0.2...v1.1.0
[1.0.2]: https://github.com/PumboMC/PumboPerms/compare/v1.0.1...v1.0.2
[1.0.1]: https://github.com/PumboMC/PumboPerms/compare/v1.0.0...v1.0.1
[1.0.0]: https://github.com/PumboMC/PumboPerms/compare/v0.1.2-beta...v1.0.0
[0.1.2-beta]: https://github.com/PumboMC/PumboPerms/compare/v0.1.1-beta...v0.1.2-beta
[0.1.1-beta]: https://github.com/PumboMC/PumboPerms/compare/v0.1.0-beta.1...v0.1.1-beta
[0.1.0-beta.1]: https://github.com/PumboMC/PumboPerms/releases/tag/v0.1.0-beta.1
