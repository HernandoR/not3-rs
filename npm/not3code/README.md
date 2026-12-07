# @not3code/not3

Runs the [Not3 Code](https://github.com/HernandoR/not3-rs) server on any machine, for example a VPS
that the Not3 Code desktop app then connects to.

```sh
npx @not3code/not3 --help
npx @not3code/not3
```

Or install it once:

```sh
npm install -g @not3code/not3
not3code --help
```

If the server's built-in browser cannot start because the host blocks its sandbox, run this once on
the host:

```sh
sudo npx @not3code/not3 browser setup
```

## Platforms

The server is Ferrum, a native binary. npm installs only the one for your machine, from an optional
dependency:

| Platform            | Package                       |
| ------------------- | ----------------------------- |
| macOS Apple Silicon | `@not3code/not3-darwin-arm64` |
| macOS Intel         | `@not3code/not3-darwin-x64`   |
| Linux x64           | `@not3code/not3-linux-x64`    |
| Linux arm64         | `@not3code/not3-linux-arm64`  |
| Windows x64         | `@not3code/not3-win32-x64`    |

The Linux binaries are static (musl), so they run on any distribution. Installing with
`--omit=optional` (or `--no-optional`) leaves the binary out and `not3code` cannot start.

The version of this package is the Not3 Code release it comes from.

## License

MIT. The server binary is [Ferrum](https://github.com/HernandoR/Ferrum), also MIT.
