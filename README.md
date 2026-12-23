# MacPaws

## Support

Send SOL, USDC or USDT on the Solana network to:

```
8Y8EWh13A1pHjTA7FSyQroj65WD3ks5kcw3QwQCS8a3
```

[Open this address in a wallet](solana:8Y8EWh13A1pHjTA7FSyQroj65WD3ks5kcw3QwQCS8a3)

- Use the Solana network only. Tokens sent on Ethereum, Base or other chains will not arrive.
- USDC and USDT must be the Solana (SPL) tokens.
- Card payments are not accepted, because card rules need an identity check.

A lightweight, customisable floating task bar for macOS, written in Rust and drawn directly with AppKit. The command panel, timers, settings, and shortcuts also run on Linux as a terminal panel.

See [`rust/README.md`](rust/README.md) for the full documentation, build instructions, configuration reference, and verification status.

## Quick start

macOS:

```sh
cd rust
brew bundle --file=requirements.txt
./scripts/make-app.sh
open MacPaws.app
```

Linux:

```sh
cd rust
cargo build --release
./target/release/macpaws
```

## License

MIT
