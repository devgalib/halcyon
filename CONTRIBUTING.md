# Contributing to Halcyon

Thank you for helping. Every size of contribution counts, and you do not need to write code:
a [report about your PC](https://github.com/devgalib/halcyon/issues/new?template=device_report.yml) is one of the most useful things.

## Where help is needed most
- Real Windows 10 and 11: nobody has run it there yet
- Intel and NVIDIA graphics on Linux
- Gamepads
- Debian, Ubuntu, Arch and other distributions

[Known limits](docs/BLOCKERS.md) lists the rest. Issues marked
[good first issue](https://github.com/devgalib/halcyon/labels/good%20first%20issue) are a good start.

## Before you start
- For a small fix, just send a pull request.
- For something larger, open an issue first, so that no work is wasted.

## Set up
See the [developer guide](docs/DEVELOPER_GUIDE.md) for packages and an overview of the code. Then:

```sh
cargo build --workspace
cargo test --workspace
```

## Before you send it
These three also run on GitHub:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

- **Run it and look at it.** Say in the pull request what you tested and on which system. Say what you did not test.
- **Keep the frame and input paths fast:** no allocation, blocking or waiting there. Measure before optimizing.
- **Write errors for people:** what happened, and what to do.
- **New dependency?** Add a line to [DEPENDENCIES.md](docs/DEPENDENCIES.md). Its license must fit Apache-2.0.
- **Changed behavior?** Update the user guide and [CHANGELOG.md](CHANGELOG.md).
- UI and core use only the traits in `vm`, never a specific virtual machine program.

## What cannot be accepted
- Google Play, other proprietary apps, or links to unofficial copies of them
- Proprietary ARM translation, or anything taken from other emulators
- Tracking, ads, or connections the user did not ask for

## License and AI tools
By contributing you agree that your work is licensed under [Apache-2.0](LICENSE).
AI tools are fine; much of Halcyon was written with one. You are responsible for what you send, so
read, understand and test it first.

Everyone here follows the [Code of Conduct](CODE_OF_CONDUCT.md).
