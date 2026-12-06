<p align="center"><img src="packaging/icons/256.png" alt="Fedcash" width="128"></p>

# Fedcash

A [Fedimint](https://fedimint.org) wallet for desktop and Android, built with [Freya](https://github.com/marc2332/freya), whose way to pay is [Cassis](https://github.com/andunieee/cassis) through the [Cassis Order Protocol](https://github.com/cassiscash/cassis_order_protocol) (COP). There are no Lightning payments.

- **Federations**: join any number of federations with their invite codes. All of them stay open while the app runs; the one in use is the one the wallet shows and pays from.
- **Wallet**: the balance of the federation in use, and what to do with it: receive and send ecash notes (within that federation), deposit bitcoin to a peg-in address and withdraw it to a bitcoin address.
- **Pay**: scan or paste a `cop://` address or a web address that publishes one. An order is a hypereffect page the merchant streams; when it sends an invoice, the wallet shows its own payment screen for it, and when it offers money (a refund) the wallet makes an invoice for it. Ecash notes, invite codes and bitcoin addresses pasted there go to their own screens; Lightning invoices are refused.
- **Activity**: every transaction of every federation, tagged by type, with its details.
- One recovery phrase covers everything: the Cassis node keys and every federation's wallet (fedimint's own BIP39 derivation, salted by the federation id) derive from it.

The layout adapts to the window: under 760 px wide there is a bottom tab bar and one column; above, a navigation rail and two columns.

## Install

Grab the file for your system from the [latest release](https://github.com/andunieee/fedcash/releases/latest), or use the commands below, which all download the latest one.

<details>
<summary>Linux</summary>

**Debian / Ubuntu**, `.deb`:
```
curl -fL "$(curl -s https://api.github.com/repos/andunieee/fedcash/releases/latest | grep -o 'https://[^"]*\.deb')" -o /tmp/fedcash.deb && sudo apt install /tmp/fedcash.deb
```

**Fedora / openSUSE**, `.rpm`:
```
curl -fL "$(curl -s https://api.github.com/repos/andunieee/fedcash/releases/latest | grep -o 'https://[^"]*\.rpm')" -o /tmp/fedcash.rpm && sudo dnf install /tmp/fedcash.rpm
```

**AppImage**, saves it to `~/.local/bin` and runs it:
```
mkdir -p ~/.local/bin && curl -fL "$(curl -s https://api.github.com/repos/andunieee/fedcash/releases/latest | grep -o 'https://[^"]*\.AppImage')" -o ~/.local/bin/fedcash.AppImage && chmod +x ~/.local/bin/fedcash.AppImage && ~/.local/bin/fedcash.AppImage
```
It needs FUSE (otherwise run it with `--appimage-extract-and-run`).

**Portable** (`.tar.gz`), unpacks it to `~/.local/lib/fedcash` and puts `fedcash` in `~/.local/bin`:
```
mkdir -p ~/.local/lib ~/.local/bin && curl -fL "$(curl -s https://api.github.com/repos/andunieee/fedcash/releases/latest | grep -o 'https://[^"]*linux-x86_64[^"]*\.tar\.gz')" | tar -xz -C ~/.local/lib && ln -sf ~/.local/lib/fedcash/bin/fedcash ~/.local/bin/fedcash
```
</details>

<details>
<summary>Windows</summary>

**Manually**: download the `windows-x64-setup-` `.msi` from the [releases page](https://github.com/andunieee/fedcash/releases) and run it. It installs for your user (no admin rights) and adds a Start menu entry and an uninstaller.

**One-liner** (PowerShell), does the same: downloads the installer and runs it.
```
$u=(irm https://api.github.com/repos/andunieee/fedcash/releases/latest).assets.browser_download_url -match 'windows-x64-setup-v'; iwr $u -OutFile $env:TEMP\fedcash-setup.msi; Start-Process $env:TEMP\fedcash-setup.msi
```

**No installer** (PowerShell): downloads the `.zip` and unzips it to `%LOCALAPPDATA%\fedcash`. No Start menu entry.
```
$u=((irm https://api.github.com/repos/andunieee/fedcash/releases/latest).assets.browser_download_url -match 'windows-x64-v.*\.zip$')[0]; iwr $u -OutFile $env:TEMP\fedcash.zip; Expand-Archive -Force $env:TEMP\fedcash.zip $env:LOCALAPPDATA; & $env:LOCALAPPDATA\fedcash\fedcash.exe
```

The app is unsigned, so SmartScreen shows "Windows protected your PC": More info → Run anyway.
</details>

<details>
<summary>macOS</summary>

Apple Silicon only, and the app is unsigned.

**Manually**: open the `macos-arm64` `.dmg` and drag Fedcash to Applications. On first launch right-click it and choose Open, or run `xattr -dr com.apple.quarantine /Applications/Fedcash.app`.

**One-liner** (Terminal), copies the app out of the `.dmg` into `/Applications` (a download made with `curl` is not quarantined, so it opens straight away):
```
curl -fL "$(curl -s https://api.github.com/repos/andunieee/fedcash/releases/latest | grep -o 'https://[^"]*\.dmg')" -o /tmp/fedcash.dmg && hdiutil attach -nobrowse -mountpoint /tmp/fedcash-dmg /tmp/fedcash.dmg && ditto /tmp/fedcash-dmg/Fedcash.app /Applications/Fedcash.app; hdiutil detach /tmp/fedcash-dmg
```
</details>

<details>
<summary>Android</summary>

Android 8+, on a 64-bit ARM phone.

**Zapstore**: install [Zapstore](https://zapstore.dev) and search for Fedcash. It keeps the app up to date.

**Manually**: download the `.apk`, open it and allow installing from this source.

**With adb**, on a phone connected over `adb`:
```
curl -fL "$(curl -s https://api.github.com/repos/andunieee/fedcash/releases/latest | grep -o 'https://[^"]*\.apk')" -o /tmp/fedcash.apk && adb install /tmp/fedcash.apk
```
</details>

## How Cassis is paid

The wallet holds each federation's fedimint client itself and sets it on the Cassis node (`set_funder`, `set_receiver`) as what funds and receives the payments of the Cassis network `fedimint::<invite code>`; the node keeps no money of its own. Payments lock LNv2 *direct HTLCs* between two clients of the federation, without a gateway (see `src/engine/fedimint.rs`), and invoices on other networks are routed through Cassis routers announced on the nostr relays set in Settings. Invoices made to answer a refund are not stored: their terms ride in the invoice metadata and the preimage is an HMAC of them (see `src/engine/invoice.rs`).

Every federation's payments settle (claims, refunds) and its deposits arrive while the app runs, whichever federation is in use.

## Layout

```
src/
  engine/          the wallet without a UI
    store.rs         orangedb: federations, deposits/withdrawals/ecash, Cassis payments, COP sessions
    federations.rs   join, switch, leave; ecash, peg-in, peg-out of the federation in use
    fedimint.rs      a federation's client, and the HTLCs it funds and claims for Cassis
    cassis.rs        pay an invoice, answer an invoicerequest
    invoice.rs       invoices the wallet keeps no record of
    transactions.rs  the lists
  app.rs           theme, routes, adaptive shell (tabs or rail)
  screens/         home, federations, onchain, ecash, pay, order, activity, settings
  ui.rs            shared widgets and layout helpers
```

Data lives in `<data>/fedcash.redb`, `<data>/cassis/` (node keys, `config.toml` with the recovery phrase, payments) and `<data>/federations/<federation id>/` (each fedimint client's RocksDB).

## Desktop

```sh
cargo run
```

`<data>` is `$FEDCASH_HOME`, else `$XDG_DATA_HOME/fedcash`, else `~/.local/share/fedcash`.

The desktop packages are built on their own OS: `just deb`, `just rpm` and `just appimage` on Linux, `just msi` on Windows, `just dmg` on macOS. They put their output in `dist/`.

## Android

Requirements: Android SDK with API 36, an NDK (27 by default in the justfile), `cargo-ndk`, and the `aarch64-linux-android` / `x86_64-linux-android` Rust targets.

```sh
just android       # build the mainnet APK and install it on connected devices
just android mutinynet  # the same for the Mutinynet (signet, test money) build
just apk           # release APK in android/app/build/outputs/apk/<network>/release
just apk mutinynet # the Mutinynet release APK
just android-lib   # only cross-compile the library
```

The Android app comes in two flavors: `mainnet` (`Fedcash`, `dev.fedcash.wallet`) and `mutinynet` (`Fedcash Mutinynet`, `dev.fedcash.wallet.mutinynet`). Their names and application ids differ, so both can be installed side by side, and the Mutinynet build turns on the `mutinynet` Cargo feature.

The APK uses the release key when one is configured: the `ANDROID_KEYSTORE_*` environment variables, a signing properties file named by `ANDROID_SIGNING_PROPERTIES` or `FEDCASH_SIGNING`, `android/keystore.properties`, or the shared `~/android-release/signing.properties`. Both build types are signed with it, so a local debug APK can update a release one; without any of them the debug key is used. RocksDB needs `libc++_shared.so`, which cargo-ndk copies next to the library.

## Publishing

Pushing a `v*` tag runs [`.github/workflows/release.yml`](.github/workflows/release.yml), which builds every Linux, Windows, macOS and Android package, creates the GitHub release and, when the secrets below are set, publishes the APK to Zapstore ([`zapstore.yaml`](zapstore.yaml)). The tag is the version: `Cargo.toml` has no `version` field, and every package reads the `v*` tag (for example, `v1.2.3` releases version `1.2.3`).

The build checks out the sibling crates that `Cargo.toml` refers to by path (`freya-hypereffect`, `freya-cop` and `hypereffect`) at the revisions pinned in the `env:` block of the workflow. Bump a revision there when the release should pick up a sibling change.

The Android jobs use the same release keystore as local builds. Add these repository secrets:

| Secret | What it is |
| --- | --- |
| `ANDROID_KEYSTORE_BASE64` | `base64 -w0 ~/android-release/release.jks` |
| `ANDROID_KEYSTORE_PASSWORD` | the keystore password |
| `ANDROID_KEY_ALIAS` | the key alias (`hyperb` for the shared key) |
| `ANDROID_KEY_PASSWORD` | the key password |
| `ZAPSTORE_OWNER_NSEC` | the `nsec` of the Nostr key that owns the Zapstore listing |

`ZAPSTORE_SIGN_WITH` can be used instead of `ZAPSTORE_OWNER_NSEC` with a `bunker://` URL. Without the Android secrets the APK is signed with the runner's debug key (and cannot update a release install), and the Zapstore job is skipped.

## Known limits

- A deposit's amount is read from the balance change, and the withdrawal fee is only known once paid.
- A federation that is left stays open until the app restarts: the node cannot be told to stop using its client.
- A federation's Cassis network is named by the invite code it was joined with.
