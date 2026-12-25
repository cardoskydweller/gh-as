# Changelog

What changed in each version, and why.

## 0.4.0 — 2026-12-25

**gh-as is open source, under the licence MIT OR Apache-2.0. It is now a Rust program.** Up to 0.3.0 it was a bash
script. The commands, the exit statuses and the text are the same. A test runs both versions through one scenario and
compares them byte for byte. These points are different:

- **`--version`** shows the commit and the date of the build. It also says when a newer release exists.
- **`./install.sh`** installs a copy, not a link into the checkout. It puts the finished file in place with one rename,
  because git runs gh-as by that path in every repo that `--setup-repo` set up. You do not have to set up a repo again:
  the path stays the same.
- **A command that cannot start, or that a signal ends,** gives one line of gh-as in place of a line of bash.
- **Control characters** in the text that gh-as prints itself show as escapes.
- **A command is always a program.** The script also ran the builtins of bash, for example `eval`.
- **A signal that ends gh-as alone** also ends its copy of stderr. The command then ends at its next line on stderr.

**Release binaries.** A tag `v<version>` starts the release workflow. It builds `aarch64-apple-darwin` and
`x86_64-unknown-linux-musl`, attests each file, and publishes the files with a `SHA256SUMS` file. The README shows how to
check them.

Earlier versions, up to 0.3.0, were private. Their history stays in the private repository.
