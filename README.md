# Fedcash

A [Fedimint](https://fedimint.org) wallet for desktop and Android, built with [Freya](https://github.com/marc2332/freya), whose way to pay is [Cassis](https://github.com/andunieee/cassis) through the [Cassis Order Protocol](https://github.com/cassiscash/cassis_order_protocol) (COP). There are no Lightning payments.

- **Federations**: join any number of federations with their invite codes. All of them stay open while the app runs; the one in use is the one the wallet shows and pays from.
- **Wallet**: the balance of the federation in use, and what to do with it: receive and send ecash notes (within that federation), deposit bitcoin to a peg-in address and withdraw it to a bitcoin address.
- **Pay**: scan or paste a `cop://` address or a web address that publishes one. An order is a hypereffect page the merchant streams; when it sends an invoice, the wallet shows its own payment screen for it, and when it offers money (a refund) the wallet makes an invoice for it. Ecash notes, invite codes and bitcoin addresses pasted there go to their own screens; Lightning invoices are refused.
- **Activity**: every transaction of every federation, tagged by type, with its details.
- One recovery phrase covers everything: the Cassis node keys and every federation's wallet (fedimint's own BIP39 derivation, salted by the federation id) derive from it.

The layout adapts to the window: under 760 px wide there is a bottom tab bar and one column; above, a navigation rail and two columns.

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

## Android

Requirements: Android SDK with API 36, an NDK (27 by default in the justfile), `cargo-ndk`, and the `aarch64-linux-android` / `x86_64-linux-android` Rust targets.

```sh
just android       # build the APK and install it on connected devices
just android-lib   # only cross-compile the library
```

The APK is signed with the key in `$FEDCASH_SIGNING` (default `/home/andunie/android-release/signing.properties`) when that file exists, else with the debug key. RocksDB needs `libc++_shared.so`, which cargo-ndk copies next to the library.

## Known limits

- A deposit's amount is read from the balance change, and the withdrawal fee is only known once paid.
- A federation that is left stays open until the app restarts: the node cannot be told to stop using its client.
- A federation's Cassis network is named by the invite code it was joined with.
