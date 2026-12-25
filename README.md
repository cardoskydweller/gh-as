# gh-as
<!-- tool: scope=any | when=whenever a gh or git command must run as a particular GitHub account (a push, a repo create, a PR) without gh auth switch, once in every fresh clone, and to start a new repo | run=gh-as <login> <gh|git command...>; gh-as --setup-repo <login>; gh-as --setup-repo --new <owner>/<repo> -->

**Run one command as a named GitHub account. The active account of `gh` does not change.**

    gh-as ex-ample git push origin main
    gh-as ex-ample gh repo create ex-ample/thing --private
    gh-as --list
    gh-as --whoami ex-ample
    gh-as --setup-repo ex-ample                 # plain `git push` in this repo, as that account
    gh-as --setup-repo --new ex-ample/thing     # a new repo, in one command

`ex-ample` and `other-example` are not real accounts. Use your own logins.

## Why it exists

The GitHub CLI can hold more than one account, but only one account is active. `gh auth switch` changes the active
account for the whole machine. Every switch needs a switch-back. If you miss one, every later command acts as the wrong
account, in this shell and in every other one.

`gh-as` does not switch. It asks `gh` for the token of the named account (`gh auth token -u <login>`). Then it gives that
token to one command, in the environment variables `GH_TOKEN` and `GITHUB_TOKEN`. `gh` reads this token, and so does the
git credential helper of `gh`. So `git push`, `git fetch` and `git clone` also work.

The user name in a remote URL does not select the account. A push to `https://ex-ample@github.com/...` fails while
another account is active. The same push succeeds with `gh-as ex-ample`.

## Install

gh-as runs on macOS and Linux. It needs `gh` 2.40 or later (the first version with more than one account) and `git`.

Download a binary and `SHA256SUMS` from the [Releases page](https://github.com/cardoskydweller/gh-as/releases). The
release workflow builds each binary from the public source. Check it before you run it:

    gh attestation verify gh-as-<version>-<target> --repo cardoskydweller/gh-as
    shasum -a 256 -c SHA256SUMS --ignore-missing

Then make the file executable and move it to a folder on your `PATH`, with the name `gh-as`.

Or build it from a clone. You need Rust 1.88 or later:

    git clone https://github.com/cardoskydweller/gh-as
    cd gh-as
    ./install.sh                 # installs a copy to ~/.local/bin; another folder: ./install.sh <dir>

Or install straight from the source:

    cargo install --git https://github.com/cardoskydweller/gh-as --locked

`./install.sh` builds first and then puts the finished file in place with one rename. The installed path is never
missing and never half written. This is important, because git runs `gh-as` by that path (see `--setup-repo`). It also
puts the commit and its date into `gh-as --version`. A plain cargo build says `(unknown sha)` there.

## Commands

    gh-as <login> <command...>                         run the command as that account
    gh-as --list                                       the accounts that gh knows; the active one has " (active)"
    gh-as --whoami <login>                             ask GitHub which account the token belongs to
    gh-as --setup-repo <login> [--undo] [<dir>...]     plain git push and fetch in a repo, as that account
    gh-as --setup-repo --new <owner>/<repo> [<dir>]    make a new repo, on this machine and on GitHub
    gh-as --version | -V                               the version, its commit and date, and if a newer release exists
    gh-as --help | -h                                  the usage

A flag of gh-as is the first argument. `gh-as <login> git --version` goes to git.

## Behaviour

- **The exit status** is that of the command. A command that a signal ends gives 128 plus the number of the signal. A
  command that does not exist gives 127. A command that cannot start gives 126.
- **An unknown account** gives exit status 2 and the list of the accounts that gh knows. gh-as never uses the active
  account in its place.
- **Wrong usage** gives exit status 2 and the usage on stderr.
- **The command starts directly.** gh-as uses no shell. The arguments go through unchanged. A shell builtin such as
  `eval` is not a program, so gh-as does not find it.
- **stdin and stdout** are those of the caller. gh-as copies stderr as it comes, so the command does not see a terminal
  there. Thus `git push` prints no progress bar.
- **The token** goes into the environment of the command and into no other place. It is not in an argument, in a file
  or in a message.
- **A "not found" gets a note.** A `gh` command can fail with `HTTP 404` (REST) or with `Could not resolve to a
  Repository` (GraphQL). GitHub gives the same answer for a private repo that the account cannot see. So the answer is
  not proof that the repo does not exist:

      $ gh-as other-example gh repo view ex-ample/thing
      GraphQL: Could not resolve to a Repository with the name 'ex-ample/thing'. (repository)
      gh-as: that not-found was answered as 'other-example'. A private repo this account cannot see returns 404 too, so this is not proof the target does not exist — ask as the owning account.

- **Control characters** in the text that gh-as prints itself show as escapes. The output of the command does not
  change.

## `--setup-repo`: plain `git push` in a repo that another account owns

    gh-as --setup-repo ex-ample [<dir>...]             # default: the repo that you are in
    gh-as --setup-repo ex-ample --undo [<dir>...]

The git credential helper of `gh` gives the token of the active account. So in a repo that another account owns, a plain
`git push` fails, for example with `could not read Password`. The setup writes two lines into the config of the repo:

    credential.https://github.com.helper =                      # empty: drops the helpers of the global config
    credential.https://github.com.helper = !PATH='<gh dir>':"$PATH" '<path>/gh-as' <login> gh auth git-credential

Then it proves the setup with `git ls-remote origin HEAD`. After that, every git command in the repo asks as `<login>`,
also from an editor or a GUI client.

- **Run it once in each clone.** A clone does not bring the config of its repo. Worktrees share it. You can run the
  setup again at any time.
- **Both paths are absolute.** Git runs a helper with the `PATH` of the caller, and a GUI client often has a short one.
  If you move `gh-as` or `gh`, run `--setup-repo` again in each repo.
- **The path of gh-as** is the one that your `PATH` finds. If that is a link, the line names the link.
- **A path that contains `'`** stops the setup, because no safe line can hold it.
- **An origin that is not `https://github.com`** gives a `SKIP` line and no helper. A helper from an earlier setup goes.
- **`--undo`** removes the helper. It keeps the commit identity.

The setup also sets `user.name` and `user.email` of the repo from the config file (below). If the config has no complete
block for the login, the setup writes the helper, sets no identity and prints the block to add. The exit status is then 0.

A failure names the next command:

    FAIL  <dir>: no origin remote. Next: git -C <dir> remote add origin https://github.com/<login>/<folder name>.git
    FAIL  <dir>: helper written but ls-remote failed as <login> (...). If the GitHub repo does not exist yet, next: gh-as <login> gh repo create <owner>/<repo> --private

The folder name is a guess for the name of the repo. You can paste a hint into a shell: gh-as quotes the directory. A
name with other characters than letters, digits, `-`, `.` and `_` shows as `<repo>`.

## `--new`: a repo that does not exist yet

    mkdir thing && cd thing
    gh-as --setup-repo --new ex-ample/thing [<dir>]

`<owner>` is the account. The command does these steps in this order and stops at the first failure:

1. Check `<owner>/<repo>`, the account and its block in the config file. The block must have a `trailer`. If a check
   fails, the command creates nothing.
2. `git init -b main` in `<dir>` (default: the current folder).
3. `git remote add origin https://github.com/<owner>/<repo>.git`. If `origin` is another URL already, the command stops.
4. `git config --local board.trailer "<trailer>"`. Tools that make commits can read this text and add it to a message.
5. `gh repo create <owner>/<repo> --private`. This is the only write on GitHub.
6. The steps of `--setup-repo`.

If step 5 fails, the steps before it stay, and the message names what to do. If only step 6 fails, correct the cause and
run `gh-as --setup-repo <login>` in the repo. Do not run `--new` again then, because the repo exists.

## The config file

`~/.config/gh-as/config.toml`, or the file that `$GH_AS_CONFIG` names. It has one block for each account:

    [[accounts]]
    login = "ex-ample"
    name = "Ex Ample"
    email = "ex.ample@example.test"
    trailer = "Reviewed-by: Ex Ample <ex.ample@example.test>"

Only `--setup-repo` reads this file, and only `--new` needs `trailer`. The file holds no token.

A value is a plain `"..."` string on one line, without backslashes. gh-as checks the keys that it needs in the block of
the account. If one has another form, gh-as stops with exit status 2 before it touches a repo. The message names the key
and the line.

## What changed from 0.3.0

Up to 0.3.0, gh-as was a bash script. Version 0.4.0 is a port to Rust. The commands, the exit statuses and the text are
the same, except for these points:

- `--version` shows the commit and the date of the build. The script read them from its checkout. It also shows when a
  newer release exists. No other command shows this.
- `./install.sh` installs a copy. Before, it made a link into the checkout.
- When a command cannot start, or a signal ends it, gh-as prints one line of its own (`gh-as: x: command not found`).
  Before, bash printed its own line there, with a line number of the script. A folder name that starts with `-` gives
  no error of bash's `cd` now.
- Control characters in the text that gh-as prints itself show as escapes.
- The command is always a program. The script also ran the builtins of bash, for example `eval`.
- When a signal ends gh-as alone (`kill <pid>`), the command ends at its next line on stderr. With the script, the
  command ran on.

## Extending

This section lists what the tool already handles. Read it before you change the tool.

- `src/main.rs` has the commands, the token lookup and `--list`.
- `src/run.rs` starts the command and copies its stderr.
- `src/setup.rs` has `--setup-repo` and `--new`.
- `src/config.rs` reads the config file. `src/shell.rs` has the `PATH` lookup, `pwd` and `printf %q` as bash does them.

The dependencies and their cost, from `cargo tree -e normal` (2026-12-25):

- `libc` (one crate) for `poll`, `signal` and `fork`.
- `toolcrates-escape` (one crate, standard library only) writes control characters as escapes.
- `toolmanifest` (no default features) tells of a newer release in `--version`. It adds 12 crates: itself, `serde`,
  `serde_core`, `serde_derive`, `serde_json`, `syn`, `quote`, `proc-macro2`, `unicode-ident`, `itoa`, `memchr` and
  `zmij`. It reads one local file and uses no network.

Cases that the tool already handles:

- **The credential helper gives the token of the active account.** `--setup-repo` replaces it in one repo.
- **A caller with a short `PATH`.** The helper line holds absolute paths.
- **A `$` or a space in a path.** The paths in the helper line are in single quotes.
- **A process that the command leaves behind,** for example a server. gh-as ends when the command ends. A small copier
  stays until that process closes its stderr. Without the copier, the next line on stderr ends the process.
- **A reader of stderr that leaves,** for example `2>&1 | head -1`. gh-as closes its pipe, so the next line on stderr ends
  the command, as it does without gh-as. A full disk does not end the command.
- **Ctrl-C.** The command gets the signal and decides. gh-as waits for it.
- **A "not found" that comes in two parts.** gh-as finds the text also when a read cuts it.
- **A hostile folder name or origin in a hint.** The hint shows a placeholder and quotes the folder.

Not built, on purpose:

- **A refresh of scopes** (`gh auth refresh -s <scope>`). It works only on the active account, so it needs a switch.
- **A rule for each folder** in the global git config. Each repo has an owner, not each folder.
- **A `--rename` of a repo.**
- **A `--public` option for `--new`,** and a flag for the trailer.
- **A check in `--new` that the GitHub repo exists already.** Use `gh-as --setup-repo <login>` for such a repo.
- **A host other than github.com.**

`cargo test` runs the tests. A fake `gh` (`tests/stub/gh`) is first on the `PATH`, so no test uses the network or your
accounts. `tests/cli.rs` tests how a command runs. `tests/setup-new.sh` tests `--setup-repo` and `--new`, with a local
repo in the place of GitHub.

## Licence

MIT or Apache-2.0, at your choice. See [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).
